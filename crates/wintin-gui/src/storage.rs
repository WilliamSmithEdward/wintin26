//! Persistent user configuration and DRY 3-level inheritable profiles:
//! `Global -> MUD -> Character` (each level uses the same `ScriptLayer` abstraction).

use crate::theme::ThemePalette;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Reusable configuration layer (optional `.tin`/`.src` file + inline TinTin commands)
/// composed in order: Global -> MUD -> Character. Later layers override earlier ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ScriptLayer {
    #[serde(default, alias = "startup_script")]
    pub script_file: String,
    #[serde(default, alias = "base_commands", alias = "override_commands")]
    pub commands: String,
}

impl ScriptLayer {
    /// Default global script layer with classic WinTin Numpad movement bindings.
    pub fn default_global() -> Self {
        Self {
            script_file: String::new(),
            commands: concat!(
                "#alias {VK_NUMPAD8} {north}\n",
                "#alias {VK_NUMPAD2} {south}\n",
                "#alias {VK_NUMPAD4} {west}\n",
                "#alias {VK_NUMPAD6} {east}\n",
                "#alias {VK_ADD} {down}\n",
                "#alias {VK_SUBTRACT} {up}",
            )
            .to_string(),
        }
    }

    /// Resolve an ordered inheritance chain of `ScriptLayer`s into `(script_files, inline_commands)`.
    pub fn resolve_chain(layers: &[&ScriptLayer]) -> (Vec<String>, Vec<String>) {
        let mut script_files = Vec::new();
        let mut inline_commands = Vec::new();
        for layer in layers {
            let s = layer.script_file.trim();
            if !s.is_empty() {
                script_files.push(s.to_string());
            }
            for line in layer.commands.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    inline_commands.push(trimmed.to_string());
                }
            }
        }
        (script_files, inline_commands)
    }
}

/// Character-specific override inheriting from Global and its parent MUD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CharacterProfile {
    pub name: String,
    #[serde(flatten)]
    pub layer: ScriptLayer,
}

/// Base MUD server profile inheriting from Global, with optional character overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MudProfile {
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(flatten)]
    pub layer: ScriptLayer,
    #[serde(default)]
    pub characters: Vec<CharacterProfile>,
}

/// Concrete launch specification after merging `Global -> MUD -> Character`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub session_name: String,
    /// Human-readable tab/window title (e.g. `"Arctic > Payne"` or `"Arctic"`).
    pub display_title: String,
    pub host: String,
    pub port: u16,
    /// Ordered script files to `#read` (Global -> MUD -> Character).
    pub script_files: Vec<String>,
    /// Ordered inline commands to execute (Global -> MUD -> Character).
    pub inline_commands: Vec<String>,
    /// Inherited `Global -> MUD` script files executed before snapshotting the baseline.
    pub inherited_scripts: Vec<String>,
    /// Inherited `Global -> MUD` inline commands executed before snapshotting the baseline.
    pub inherited_commands: Vec<String>,
    /// Character's `.tin` script path (loaded after inherited layers and auto-saved on prompt edits).
    pub character_script: Option<PathBuf>,
    /// Legacy character inline commands executed after `character_script`.
    pub character_commands: Vec<String>,
    /// Open directly in a detached OS window (ideal for isolated UIA automation).
    pub detached_window: bool,
}

impl MudProfile {
    /// Merge `Global -> MUD -> optional Character` into an ordered `LaunchSpec`.
    pub fn resolve_launch(
        &self,
        global: &ScriptLayer,
        char_idx: Option<usize>,
        detached_window: bool,
    ) -> LaunchSpec {
        let ch_opt = char_idx.and_then(|i| self.characters.get(i));
        let (inherited_scripts, inherited_commands) =
            ScriptLayer::resolve_chain(&[global, &self.layer]);
        let (character_script, character_commands) = match ch_opt {
            Some(ch) => {
                let (mut files, cmds) = ScriptLayer::resolve_chain(&[&ch.layer]);
                (files.pop().map(PathBuf::from), cmds)
            }
            None => (None, Vec::new()),
        };

        let mut layers: Vec<&ScriptLayer> = vec![global, &self.layer];
        if let Some(ch) = ch_opt {
            layers.push(&ch.layer);
        }
        let (script_files, inline_commands) = ScriptLayer::resolve_chain(&layers);

        let (session_name, display_title) = match ch_opt {
            Some(ch) if !ch.name.trim().is_empty() => {
                let ch_name = ch.name.trim();
                (ch_name.to_string(), format!("{} > {}", self.name, ch_name))
            }
            _ => (self.name.clone(), self.name.clone()),
        };

        LaunchSpec {
            session_name,
            display_title,
            host: self.host.clone(),
            port: self.port,
            script_files,
            inline_commands,
            inherited_scripts,
            inherited_commands,
            character_script,
            character_commands,
            detached_window,
        }
    }
}

pub const CURRENT_SETTINGS_VERSION: u32 = 2;

/// Shared file picker for WinTin script files (`.tin`, `.txt`, `.rc`, `.src`).
pub fn pick_script_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("WinTin scripts", &["tin", "txt", "rc", "src"])
        .pick_file()
}

/// Persisted GUI + engine user settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default)]
    pub settings_version: u32,
    pub font_family: String,
    pub font_size: f32,
    pub line_height_mult: f32,
    pub ui_scale: f32,
    pub wrap_length: usize,
    pub auto_wrap_viewport: bool,
    pub max_scrollback_lines: usize,
    pub show_sidebar: bool,
    pub raw_ansi_mode: bool,

    // Optional user color overrides.
    pub custom_fg: Option<[u8; 3]>,
    pub custom_bg: Option<[u8; 3]>,
    pub custom_ansi_normal: Option<[[u8; 3]; 8]>,
    pub custom_ansi_bright: Option<[[u8; 3]; 8]>,

    // MSP Sound options.
    pub msp_active: bool,
    pub msp_require_newline: bool,
    pub msp_echo: bool,
    pub msp_dir: String,

    // Global script/commands layer inherited by every MUD and character.
    #[serde(default = "ScriptLayer::default_global")]
    pub global: ScriptLayer,

    // Quick Connect last used + saved MUD profiles.
    pub last_host: String,
    pub last_port: Option<u16>,
    pub profiles: Vec<MudProfile>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            settings_version: CURRENT_SETTINGS_VERSION,
            font_family: "Auto".to_string(),
            font_size: 15.0,
            line_height_mult: 1.24,
            ui_scale: 1.0,
            wrap_length: 120,
            auto_wrap_viewport: true,
            max_scrollback_lines: 200_000,
            show_sidebar: true,
            raw_ansi_mode: false,
            custom_fg: None,
            custom_bg: None,
            custom_ansi_normal: None,
            custom_ansi_bright: None,
            msp_active: false,
            msp_require_newline: false,
            msp_echo: false,
            msp_dir: String::new(),
            global: ScriptLayer::default_global(),
            last_host: String::new(),
            last_port: None,
            profiles: vec![MudProfile {
                name: "SlothMUD".to_string(),
                host: "slothmud.org".to_string(),
                port: 6101,
                layer: ScriptLayer::default(),
                characters: Vec::new(),
            }],
        }
    }
}

impl AppSettings {
    /// Build a Quick Connect `LaunchSpec` inheriting the Global script layer.
    pub fn quick_launch(
        &self,
        name: String,
        host: String,
        port: u16,
        detached_window: bool,
    ) -> LaunchSpec {
        let (script_files, inline_commands) = ScriptLayer::resolve_chain(&[&self.global]);
        LaunchSpec {
            display_title: name.clone(),
            session_name: name,
            host,
            port,
            inherited_scripts: script_files.clone(),
            inherited_commands: inline_commands.clone(),
            character_script: None,
            character_commands: Vec::new(),
            script_files,
            inline_commands,
            detached_window,
        }
    }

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

    /// Directory where default per-character `.tin` scripts are stored.
    pub fn scripts_dir() -> PathBuf {
        Self::config_path()
            .and_then(|p| p.parent().map(|d| d.join("scripts")))
            .unwrap_or_else(|| PathBuf::from("scripts"))
    }

    /// Collect all non-empty script paths across Global, MUDs, and Characters,
    /// optionally excluding one `(mud_idx, Option<char_idx>)` owner.
    pub fn collect_script_paths(&self, exclude: Option<(usize, Option<usize>)>) -> Vec<String> {
        let mut out = Vec::new();
        if !self.global.script_file.trim().is_empty() {
            out.push(self.global.script_file.trim().to_string());
        }
        for (m_idx, mud) in self.profiles.iter().enumerate() {
            if exclude != Some((m_idx, None)) && !mud.layer.script_file.trim().is_empty() {
                out.push(mud.layer.script_file.trim().to_string());
            }
            for (c_idx, ch) in mud.characters.iter().enumerate() {
                if exclude != Some((m_idx, Some(c_idx))) && !ch.layer.script_file.trim().is_empty()
                {
                    out.push(ch.layer.script_file.trim().to_string());
                }
            }
        }
        out
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut settings: Self = serde_json::from_str(&content).unwrap_or_default();
        // Migrate pre-v2 configs that persisted the legacy 80-column hard wrap default.
        if settings.settings_version < CURRENT_SETTINGS_VERSION {
            if !settings.auto_wrap_viewport && settings.wrap_length == 80 {
                settings.auto_wrap_viewport = true;
                settings.wrap_length = 120;
            }
            settings.settings_version = CURRENT_SETTINGS_VERSION;
        }
        settings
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

    pub fn effective_palette(&self) -> ThemePalette {
        let mut pal = ThemePalette::charcoal();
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

/// Sanitize a name component for safe Windows filenames (`< > : " / \ | ? *`,
/// control chars, trailing dots/spaces, and Windows reserved device names).
pub fn sanitize_windows_filename_part(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        let valid = ch.is_ascii_alphanumeric() || ch == '-' || ch == '_';
        if valid {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    while out.ends_with('_') || out.ends_with('.') || out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        return "unnamed".to_string();
    }
    let upper = out.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        format!("_{out}")
    } else {
        out
    }
}

/// Build the default Windows-safe script filename `<mud>_<character>.tin` in `dir`.
pub fn default_character_script_path_in(dir: &std::path::Path, mud_name: &str, char_name: &str) -> PathBuf {
    let mud = sanitize_windows_filename_part(mud_name);
    let ch = sanitize_windows_filename_part(char_name);
    dir.join(format!("{mud}_{ch}.tin"))
}

/// Build the default Windows-safe script path in `AppSettings::scripts_dir()`.
pub fn default_character_script_path(mud_name: &str, char_name: &str) -> PathBuf {
    default_character_script_path_in(&AppSettings::scripts_dir(), mud_name, char_name)
}

fn path_matches_any(candidate: &std::path::Path, existing: &[String]) -> bool {
    let cand_norm = candidate.to_string_lossy().to_ascii_lowercase();
    existing
        .iter()
        .any(|p| p.trim().to_ascii_lowercase() == cand_norm)
}

/// Check if `desired` already exists on disk or is already referenced by another profile.
/// If conflicted, returns `Some(suggested_unique_path)` (e.g. `arctic_payne_2.tin`).
pub fn detect_script_conflict(desired: &std::path::Path, existing_scripts: &[String]) -> Option<PathBuf> {
    if !desired.exists() && !path_matches_any(desired, existing_scripts) {
        return None;
    }
    let parent = desired.parent().unwrap_or_else(|| std::path::Path::new(""));
    let stem = desired
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("script");
    let ext = desired
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("tin");
    for n in 2..=9999u32 {
        let candidate = parent.join(format!("{stem}_{n}.{ext}"));
        if !candidate.exists() && !path_matches_any(&candidate, existing_scripts) {
            return Some(candidate);
        }
    }
    Some(parent.join(format!("{stem}_new.{ext}")))
}

/// Create a starter `.tin` file on disk if it does not already exist.
pub fn ensure_starter_script_file(path: &std::path::Path, mud_name: &str, char_name: &str) {
    if path.exists() {
        return;
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(
        path,
        format!("#nop WinTin26 character script: {mud_name} > {char_name}\n"),
    );
}
