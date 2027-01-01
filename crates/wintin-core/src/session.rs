//! Session model ported from `old-source/TINTIN.h` (`struct session`) and
//! `old-source/SESSION.c`.

use crate::ansi::strip_ansi_cow;
use crate::bpp::BppMudState;
use crate::config::{HISTORY_SIZE, MAX_BPP_LINES};
use crate::list::{ListMode, TinList};
use crate::screen::ScreenBuffer;
use crate::telnet::TelnetCodec;
use std::collections::VecDeque;
use std::fs::File;

/// Maximum number of sticky high-priority lines retained in `Session::panel_log`
/// (exposed on the dedicated UIA `Panel output (<name>)` node).
pub const PANEL_LOG_CAPACITY: usize = 50;

/// Common lists shared across sessions (copied into each new session and
/// optionally written back when a session ends if `update_common` is true).
#[derive(Debug, Clone, Default)]
pub struct CommonLists {
    pub aliases: TinList,
    pub actions: TinList,
    pub subs: TinList,
    pub myvars: TinList,
    pub highs: TinList,
    pub antisubs: TinList,
    pub pathdirs: TinList,
}

impl CommonLists {
    pub fn clear(&mut self) {
        self.aliases.clear();
        self.actions.clear();
        self.subs.clear();
        self.myvars.clear();
        self.highs.clear();
        self.antisubs.clear();
        self.pathdirs.clear();
    }
}

/// Complete state of a single MUD session.
pub struct Session {
    /// Unique monotonic session ID (never reused across session lifecycles).
    pub id: u64,
    pub name: String,
    pub address: String,
    pub host: String,
    pub port: u16,
    pub connected: bool,
    pub tickstatus: bool,
    pub snoopstatus: bool,
    pub ignore: bool,
    pub logfile: Option<File>,
    pub logfile_path: Option<String>,
    /// Monotonic counter bumped whenever any persistent scripting list mutates.
    pub script_version: u64,

    pub aliases: TinList,
    pub actions: TinList,
    pub subs: TinList,
    pub myvars: TinList,
    pub highs: TinList,
    pub antisubs: TinList,
    pub captures: TinList,
    pub path: TinList,
    pub pathdirs: TinList,

    /// Most recent command at index 0 (`HISTORY.c` semantics).
    pub history: VecDeque<String>,

    /// Partial line buffered across TCP chunks when no newline or prompt signal arrived yet.
    pub partial_line: String,
    /// True when the last flushed MUD chunk ended with an unterminated prompt (e.g. `Exits:NEU> `),
    /// so subsequent server output without a leading newline drops down to a fresh line.
    pub prompt_unterminated: bool,
    /// Per-session current display column for word-wrapping (fixes static `length` bug in `MAIN.C`).
    pub wrap_col: usize,
    /// Whether this session is inside an ANSI escape sequence during streaming wrap.
    pub in_ansi: bool,

    /// Per-session Telnet protocol state machine.
    pub telnet: TelnetCodec,
    /// Whether password prompt or Telnet `WILL ECHO` is currently hiding user input.
    pub hide_input: bool,

    /// BPP Smart Client state (`packet.cpp`).
    pub bpp: BppMudState,
    pub in_bpp_packet: bool,
    pub bpp_lines: Vec<String>,

    /// Dedicated scrollback buffer for this session (supports independent multi-tab & multi-window views).
    pub buffer: ScreenBuffer,

    /// Sticky high-priority comms/panel ring buffer populated via `#panel` (never scrolled out by combat/speedwalk).
    pub panel_log: VecDeque<String>,
    /// Monotonic counter incremented whenever `panel_log` changes.
    pub panel_log_seq: u64,

    /// Unread line count when this session is not currently visible.
    pub unread_lines: usize,
}

impl Session {
    pub fn new(
        id: u64,
        name: String,
        host: String,
        port: u16,
        common: &CommonLists,
        default_ignore: bool,
    ) -> Self {
        let address = format!("{host} {port}");
        Self {
            id,
            name,
            address,
            host,
            port,
            connected: true,
            tickstatus: false,
            snoopstatus: false,
            ignore: default_ignore,
            logfile: None,
            logfile_path: None,
            script_version: 0,
            aliases: common.aliases.copy_sorted(ListMode::Alpha),
            actions: common.actions.copy_sorted(ListMode::Priority),
            subs: common.subs.copy_sorted(ListMode::Alpha),
            myvars: common.myvars.copy_sorted(ListMode::Alpha),
            highs: common.highs.copy_sorted(ListMode::Alpha),
            antisubs: common.antisubs.copy_sorted(ListMode::Alpha),
            captures: TinList::new(),
            path: TinList::new(),
            pathdirs: common.pathdirs.copy_sorted(ListMode::Alpha),
            history: VecDeque::with_capacity(HISTORY_SIZE),
            partial_line: String::new(),
            prompt_unterminated: false,
            wrap_col: 0,
            in_ansi: false,
            telnet: TelnetCodec::default(),
            hide_input: false,
            bpp: BppMudState::default(),
            in_bpp_packet: false,
            bpp_lines: Vec::with_capacity(MAX_BPP_LINES),
            buffer: ScreenBuffer::default(),
            panel_log: VecDeque::with_capacity(PANEL_LOG_CAPACITY),
            panel_log_seq: 0,
            unread_lines: 0,
        }
    }

    /// Clear all per-session lists (`#killall`).
    pub fn clear_lists(&mut self) {
        self.aliases.clear();
        self.actions.clear();
        self.subs.clear();
        self.myvars.clear();
        self.highs.clear();
        self.antisubs.clear();
        self.captures.clear();
        self.path.clear();
        self.pathdirs.clear();
        self.script_version = self.script_version.wrapping_add(1);
    }

    /// Push a command to the front of session history (index 0 = most recent).
    pub fn insert_history(&mut self, cmd: &str) {
        if self.history.len() >= HISTORY_SIZE {
            self.history.pop_back();
        }
        self.history.push_front(cmd.to_string());
    }

    /// Expand `!` history references (`!!`, `!N`, `!prefix`) matching `HISTORY.c::do_history`,
    /// then insert the resulting command into session history.
    pub fn expand_and_record_history(&mut self, input: &str) -> String {
        let trimmed = input.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let mut resolved = input.to_string();

        if let Some(after_bang) = trimmed.strip_prefix('!') {
            if let Some(rest) = after_bang.strip_prefix('!') {
                if let Some(last) = self.history.front() {
                    resolved = format!("{last}{rest}");
                }
            } else if after_bang.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                let digits_len = after_bang
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                if let Ok(idx) = after_bang[..digits_len].parse::<usize>() {
                    if let Some(entry) = self.history.get(idx) {
                        resolved = format!("{entry}{}", &after_bang[digits_len..]);
                    }
                }
            } else if !after_bang.is_empty() {
                if let Some(entry) = self.history.iter().find(|h| h.starts_with(after_bang)) {
                    resolved = entry.clone();
                }
            }
        }

        self.insert_history(&resolved);
        resolved
    }

    /// Append a high-priority line to this session's sticky panel ring buffer
    /// (stripping ANSI escape codes so UIA consumers receive clean plain text).
    pub fn push_panel_log(&mut self, text: &str) {
        let plain = strip_ansi_cow(text);
        let trimmed = plain.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return;
        }
        if self.panel_log.len() >= PANEL_LOG_CAPACITY {
            self.panel_log.pop_front();
        }
        self.panel_log.push_back(trimmed.to_string());
        self.panel_log_seq = self.panel_log_seq.wrapping_add(1);
    }

    /// Clear this session's sticky panel ring buffer.
    pub fn clear_panel_log(&mut self) {
        if !self.panel_log.is_empty() {
            self.panel_log.clear();
            self.panel_log_seq = self.panel_log_seq.wrapping_add(1);
        }
    }

    /// Snapshot all persistent scripting lists (`aliases`, `actions`, `subs`, `myvars`,
    /// `highs`, `antisubs`, `pathdirs`) for diffing and auto-saving character scripts.
    pub fn snapshot_lists(&self) -> CommonLists {
        CommonLists {
            aliases: self.aliases.clone(),
            actions: self.actions.clone(),
            subs: self.subs.clone(),
            myvars: self.myvars.clone(),
            highs: self.highs.clone(),
            antisubs: self.antisubs.clone(),
            pathdirs: self.pathdirs.clone(),
        }
    }
}
