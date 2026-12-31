//! Global WinTin configuration, defaults, and constants ported from
//! `old-source/TINTIN.h` and `old-source/MAIN.C`.

use serde::{Deserialize, Serialize};

pub const VERSION_NUM: &str = "v1.80 (WinTin26 Rust)";
pub const LEGACY_VERSION_NUM: &str = "v1.80  ";
pub const DEFAULT_OPEN: char = '{';
pub const DEFAULT_CLOSE: char = '}';
pub const DEFAULT_TINTIN_CHAR: char = '#';
pub const DEFAULT_VERBATIM_CHAR: char = '\\';
pub const HISTORY_SIZE: usize = 500;
pub const MAX_PATH_LENGTH: usize = 200;
pub const MAX_BPP_LINES: usize = 200;
pub const DEFAULT_SCREEN_WIDTH: usize = 80;
pub const DEFAULT_BUFFER_SIZE: usize = 200_000;
pub const PROMPT_FOR_PW_TEXT: &str = "assword:";
pub const MAX_PARSE_DEPTH: usize = 64;

/// Indices into `mesvar` matching `MAIN.C` and `MISC.C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageCategory {
    Aliases = 0,
    Actions = 1,
    Substitutes = 2,
    Antisubstitutes = 3,
    Highlights = 4,
    Variables = 5,
    Pathdirs = 6,
}

/// Core runtime flags mirroring WinTin's globals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineConfig {
    pub tintin_char: char,
    pub verbatim_char: char,
    pub echo: bool,
    pub speedwalk: bool,
    pub togglesubs: bool,
    pub presub: bool,
    pub redraw: bool,
    pub update_common: bool,
    pub verbatim: bool,
    pub verbose: bool,
    pub bpp_mode: bool,
    pub wrap_length: usize,
    pub mesvar: [bool; 7],
    pub msp_active: bool,
    pub msp_require_newline: bool,
    pub msp_echo: bool,
    pub msp_dir: String,
    pub tick_size: u64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            tintin_char: DEFAULT_TINTIN_CHAR,
            verbatim_char: DEFAULT_VERBATIM_CHAR,
            echo: false,
            speedwalk: true,
            togglesubs: false,
            presub: true,
            redraw: true,
            update_common: true,
            verbatim: false,
            verbose: false,
            bpp_mode: false,
            wrap_length: DEFAULT_SCREEN_WIDTH,
            mesvar: [true; 7],
            msp_active: false,
            msp_require_newline: false,
            msp_echo: false,
            msp_dir: String::new(),
            tick_size: 10,
        }
    }
}

impl EngineConfig {
    pub fn mesvar_enabled(&self, cat: MessageCategory) -> bool {
        self.mesvar[cat as usize]
    }

    pub fn set_wrap_length(&mut self, len: usize) {
        self.wrap_length = len.clamp(10, 1000);
    }
}
