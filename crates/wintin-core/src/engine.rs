//! Core WinTin26 engine uniting sessions, command parsing, triggers, aliases,
//! variables, highlights, substitutes, paths, ticks, screen windows, MSP, BPP,
//! and Telnet I/O. Faithfully ports `MAIN.C`, `PARSE.C`, `ACTION.c`, `ALIAS.c`,
//! `ANTISUB.c`, `SUBSTITU.c`, `VARIABLE.c`, `IVARS.c`, `PATH.c`, `HISTORY.c`,
//! `TICKS.c`, `FILES.c`, `TEXT.c`, `MISC.C`, and `SESSION.c`.

use crate::action::{
    apply_captures, bind_alias_args, check_one_action_with_pattern, substitute_vars,
    substitute_vars_cow, test_action_pattern, ActionVars,
};
use crate::ansi::{has_window_switch, split_window_switches, strip_ansi_cow};
use crate::config::{
    EngineConfig, MessageCategory, MAX_BPP_LINES, MAX_PARSE_DEPTH, MAX_PATH_LENGTH,
    PROMPT_FOR_PW_TEXT, VERSION_NUM,
};
use crate::files::{
    find_default_rc_file, find_default_tab_file, format_command_file, parse_src_file_commands,
    read_tab_file, write_tab_file,
};
use crate::glob::is_abrev;
use crate::help::lookup_help;
use crate::highlight::{apply_highlights, is_valid_highlight_spec};
use crate::ivars::{eval_expression, EvalError};
use crate::list::{ListMode, TinList};
use crate::mapper::MapperState;
use crate::msp::{process_msp_line, MspAction, MspState};
use crate::parser_args::{
    expand_speedwalk, full_dir, get_arg_all, get_arg_in_braces, get_arg_stop_spaces,
    get_arg_with_spaces, is_speedwalk_dirs, space_out,
};
use crate::screen::ScreenBuffer;
use crate::session::{CommonLists, Session};
use crate::telnet::TelnetEvent;
use crate::variable::{
    remove_list_element, select_list_element, substitute_myvars, substitute_myvars_cow,
};
use std::borrow::Cow;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Logical output window slots matching `wins[12]` in `MAIN.C`.
pub const WIN_MAIN: usize = 0;
pub const WIN_INPUT: usize = 10;
pub const WIN_DEBUG: usize = 11;
pub const NUM_WINDOWS: usize = 12;

/// A logical WinTin terminal window (main, child 1..9, split input 10, debug 11).
#[derive(Debug, Clone)]
pub struct OutputWindow {
    pub id: usize,
    pub title: String,
    pub open: bool,
    pub buffer: ScreenBuffer,
    pub unread_lines: usize,
}

impl OutputWindow {
    fn new(id: usize, title: &str, open: bool) -> Self {
        Self {
            id,
            title: title.to_string(),
            open,
            buffer: ScreenBuffer::default(),
            unread_lines: 0,
        }
    }
}

/// Soft pale yellow ANSI SGR for locally echoed user commands.
const USER_INPUT_ECHO_ANSI: &str = "\x1b[38;2;242;229;168m";
/// Soft pale orange ANSI SGR for commands sent by triggered `#action` rules.
const ACTION_ECHO_ANSI: &str = "\x1b[38;2;245;190;142m";
/// WinTin revert-to-previous-color SGR sequence.
const ECHO_RESET_ANSI: &str = "\x1b[99m";

/// Side-effect events emitted by `WinTinEngine` for the host/GUI/network layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    /// Request the host to open a live TCP connection for a newly created session.
    ConnectTcp {
        session_name: String,
        host: String,
        port: u16,
    },
    /// Send a line of text (newline appended by transport) to a connected session.
    SendLine {
        session_name: String,
        line: String,
    },
    /// Send raw bytes (e.g. Telnet IAC responses) to a connected session.
    SendRaw {
        session_name: String,
        bytes: Vec<u8>,
    },
    /// Close the underlying TCP socket for a session.
    DisconnectSession {
        session_name: String,
    },
    /// Terminal BEL or `#bell`.
    Bell,
    /// Direct `#sound <file>` command.
    PlaySound(String),
    /// Direct `#music <file>` command.
    PlayMusic(String),
    /// Processed MSP sound/music action.
    Msp(MspAction),
    /// Update custom status bar panel (`index`: 0 or 1).
    PanelText {
        index: usize,
        text: String,
    },
    /// `#split` / `#unsplit` toggled.
    SplitModeChanged(bool),
    /// `#openwin` opened or renamed a child window.
    WindowOpened {
        id: usize,
        title: String,
    },
    /// `#end` requested application shutdown.
    QuitRequested,
    /// Display BPP Smart Client view.
    ShowSmartClient,
}

/// Counts tracked during `#read` / `#readsrc` load summaries.
#[derive(Debug, Clone, Default)]
struct LoadCounters {
    aliases: usize,
    actions: usize,
    subs: usize,
    vars: usize,
    highs: usize,
    antisubs: usize,
    pathdirs: usize,
}

/// Complete WinTin26 stateful engine.
pub struct WinTinEngine {
    pub config: EngineConfig,
    pub common: CommonLists,
    pub sessions: Vec<Session>,
    pub active_session: Option<usize>,
    pub windows: Vec<OutputWindow>,
    pub panels: [String; 2],
    pub tab_words: Vec<String>,
    pub mapper: MapperState,
    pub msp_state: MspState,

    pub splitting: bool,
    pub term_echoing: bool,
    pub puts_echoing: bool,
    pub prev_command: String,

    action_vars: ActionVars,
    in_mud_line: bool,
    in_action_depth: usize,
    action_echo_ses_id: Option<u64>,
    pending_action_echoes: Vec<String>,
    return_flag: bool,
    parse_depth: usize,
    counters: LoadCounters,

    started_at: Instant,
    tick_origin_secs: u64,
    last_tick_sec: u64,
    pub sec_to_tick: u64,

    rng_state: u64,
    next_session_id: u64,
    events: Vec<EngineEvent>,
}

impl Default for WinTinEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinTinEngine {
    pub fn new() -> Self {
        let now_secs = current_unix_secs();
        let mut windows = Vec::with_capacity(NUM_WINDOWS);
        windows.push(OutputWindow::new(WIN_MAIN, "WinTin26", true));
        for id in 1..10 {
            windows.push(OutputWindow::new(id, &format!("Window {id}"), false));
        }
        windows.push(OutputWindow::new(WIN_INPUT, "Input", false));
        windows.push(OutputWindow::new(WIN_DEBUG, "Debug", false));

        Self {
            config: EngineConfig::default(),
            common: CommonLists::default(),
            sessions: Vec::new(),
            active_session: None,
            windows,
            panels: [String::new(), String::new()],
            tab_words: Vec::new(),
            mapper: MapperState::default(),
            msp_state: MspState::default(),
            splitting: false,
            term_echoing: true,
            puts_echoing: true,
            prev_command: String::new(),
            action_vars: ActionVars::default(),
            in_mud_line: false,
            in_action_depth: 0,
            action_echo_ses_id: None,
            pending_action_echoes: Vec::new(),
            return_flag: true,
            parse_depth: 0,
            counters: LoadCounters::default(),
            started_at: Instant::now(),
            tick_origin_secs: now_secs,
            last_tick_sec: 0,
            sec_to_tick: 10,
            rng_state: now_secs ^ 0x9E37_79B9_7F4A_7C15,
            next_session_id: 1,
            events: Vec::new(),
        }
    }

    /// Run WinTin startup initialization (`tininit` in `MAIN.C`):
    /// loads `tab.txt`, optional startup command file (or default `tintinrc`), and prints banner.
    pub fn initialize(&mut self, startup_rc: Option<&str>, home_dir: Option<&str>) {
        if let Some(tab_path) = find_default_tab_file(home_dir) {
            if let Ok(words) = read_tab_file(&tab_path) {
                self.tab_words = words;
                self.tintin_puts(
                    &format!("tab completion file '{}' loaded.\n", tab_path.display()),
                    None,
                );
            }
        }

        if let Some(path) = startup_rc.filter(|s| !s.is_empty() && !s.starts_with('-')) {
            if Path::new(path).is_file() {
                self.tintin_puts(&format!("Reading command file '{path}'.\n"), None);
                self.cmd_read(path, self.active_session);
            } else {
                self.tintin_puts(&format!("Can't find command file '{path}'."), None);
            }
        } else if let Some(rc) = find_default_rc_file(home_dir) {
            let rc_str = rc.to_string_lossy().to_string();
            self.tintin_puts(&format!("Reading command file '{rc_str}'.\n"), None);
            self.cmd_read(&rc_str, self.active_session);
        }

        self.cmd_version();
    }

    /// Drain all pending side-effect events produced since the last call.
    pub fn drain_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn active_session(&self) -> Option<&Session> {
        self.active_session.and_then(|i| self.sessions.get(i))
    }

    pub fn active_session_mut(&mut self) -> Option<&mut Session> {
        self.active_session.and_then(|i| self.sessions.get_mut(i))
    }

    pub fn active_session_name(&self) -> Option<&str> {
        self.active_session().map(|s| s.name.as_str())
    }

    pub fn find_session_index(&self, name: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.name == name)
    }

    pub fn find_session_by_id(&self, id: u64) -> Option<usize> {
        self.sessions.iter().position(|s| s.id == id)
    }

    /// Switch the active session by name.
    pub fn activate_session(&mut self, name: &str) -> bool {
        if let Some(idx) = self.find_session_index(name) {
            self.active_session = Some(idx);
            self.sessions[idx].unread_lines = 0;
            self.tintin_puts(&format!("#SESSION '{name}' ACTIVATED."), Some(idx));
            true
        } else {
            false
        }
    }

    /// True if password input should be masked for the active session.
    pub fn is_password_mode(&self) -> bool {
        self.is_password_mode_for(self.active_session)
    }

    /// True if password input should be masked for a specific session (or active/global).
    pub fn is_password_mode_for(&self, ses_idx: Option<usize>) -> bool {
        !self.term_echoing
            || ses_idx
                .and_then(|i| self.sessions.get(i))
                .is_some_and(|s| s.hide_input)
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Deterministic PRNG seed setter for tests.
    pub fn set_rng_seed(&mut self, seed: u64) {
        self.rng_state = seed.max(1);
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng_state;
        if x == 0 {
            x = 0xDEAD_BEEF_CAFE_BABE;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Create and activate a session directly (used by `#session` and GUI Connect dialog).
    /// Returns `Ok(session_index)` and emits `EngineEvent::ConnectTcp`.
    pub fn create_session(
        &mut self,
        name: &str,
        host: &str,
        port: u16,
    ) -> Result<usize, String> {
        if name.trim().is_empty() {
            return Err("#SPECIFY A SESSION NAME.".to_string());
        }
        if self.find_session_index(name).is_some() {
            return Err("#THERE'S A SESSION WITH THAT NAME ALREADY.".to_string());
        }
        if host.trim().is_empty() {
            return Err("#HEY! SPECIFY AN ADDRESS WILL YOU?".to_string());
        }

        let id = self.next_session_id;
        self.next_session_id += 1;
        let ses = Session::new(
            id,
            name.to_string(),
            host.to_string(),
            port,
            &self.common,
            false,
        );
        self.sessions.push(ses);
        let idx = self.sessions.len() - 1;
        self.active_session = Some(idx);

        self.tintin_puts(&format!("#Trying to connect to {host}:{port}..."), Some(idx));
        self.events.push(EngineEvent::ConnectTcp {
            session_name: name.to_string(),
            host: host.to_string(),
            port,
        });
        Ok(idx)
    }

    /// Attach an already-established / simulated session (useful for tests or offline demos).
    pub fn create_local_session(&mut self, name: &str, host: &str, port: u16) -> Result<usize, String> {
        if self.find_session_index(name).is_some() {
            return Err("#THERE'S A SESSION WITH THAT NAME ALREADY.".to_string());
        }
        let id = self.next_session_id;
        self.next_session_id += 1;
        let ses = Session::new(
            id,
            name.to_string(),
            host.to_string(),
            port,
            &self.common,
            false,
        );
        self.sessions.push(ses);
        let idx = self.sessions.len() - 1;
        self.active_session = Some(idx);
        Ok(idx)
    }

    /// Mark a session disconnected and clean it up (faithful port of `cleanup_session`).
    pub fn handle_session_closed(&mut self, name: &str, reason: Option<&str>) {
        let Some(idx) = self.find_session_index(name) else {
            return;
        };
        let removed = self.sessions.remove(idx);

        if self.config.update_common {
            self.common.aliases = removed.aliases;
            self.common.actions = removed.actions;
            self.common.subs = removed.subs;
            self.common.myvars = removed.myvars;
            self.common.highs = removed.highs;
            self.common.antisubs = removed.antisubs;
            self.common.pathdirs = removed.pathdirs;
        }

        // Route session lifecycle notices to the global console (`WIN_MAIN`) only so
        // closing/disconnecting one session never pollutes another live session's window.
        let died_msg = if let Some(reason) = reason.filter(|r| !r.is_empty()) {
            format!("#SESSION '{}' DIED ({reason}).", removed.name)
        } else {
            format!("#SESSION '{}' DIED.", removed.name)
        };
        if self.puts_echoing {
            self.show_in_window(&format!("{died_msg}\r\n"), WIN_MAIN);
        }

        self.events.push(EngineEvent::DisconnectSession {
            session_name: removed.name,
        });

        match self.active_session {
            Some(active) if active == idx => {
                if self.sessions.is_empty() {
                    self.active_session = None;
                    if self.puts_echoing {
                        self.show_in_window("#THERE'S NO ACTIVE SESSION NOW.\r\n", WIN_MAIN);
                    }
                } else {
                    let next = idx.min(self.sessions.len() - 1);
                    self.active_session = Some(next);
                    let next_name = self.sessions[next].name.clone();
                    if self.puts_echoing {
                        self.show_in_window(
                            &format!("#SESSION '{next_name}' ACTIVATED.\r\n"),
                            WIN_MAIN,
                        );
                    }
                }
            }
            Some(active) if active > idx => {
                self.active_session = Some(active - 1);
            }
            _ => {}
        }
    }

    /// Mark a live session disconnected WITHOUT closing/removing it so its tab or
    /// popped-out OS window stays open for inspection and one-click Reconnect.
    pub fn mark_session_disconnected(&mut self, name: &str, reason: Option<&str>) {
        let Some(idx) = self.find_session_index(name) else {
            return;
        };
        let was_connected = self.sessions[idx].connected;
        self.sessions[idx].connected = false;
        self.sessions[idx].hide_input = false;
        if self.active_session == Some(idx) {
            self.term_echoing = true;
        }
        if was_connected {
            let msg = if let Some(reason) = reason.filter(|r| !r.is_empty()) {
                format!("#SESSION '{name}' DISCONNECTED ({reason}).")
            } else {
                format!("#SESSION '{name}' DISCONNECTED.")
            };
            self.tintin_puts2(&msg, Some(idx));
        }
        self.events.push(EngineEvent::DisconnectSession {
            session_name: name.to_string(),
        });
    }

    /// Reconnect an existing (disconnected) session in-place, preserving its tab/window,
    /// scrollback buffer, and scripting lists (`aliases`, `actions`, `myvars`, etc.).
    pub fn reconnect_session(&mut self, name: &str) -> bool {
        let Some(idx) = self.find_session_index(name) else {
            return false;
        };
        let host = self.sessions[idx].host.clone();
        let port = self.sessions[idx].port;
        self.sessions[idx].connected = true;
        self.sessions[idx].hide_input = false;
        self.sessions[idx].partial_line.clear();
        self.sessions[idx].telnet = crate::telnet::TelnetCodec::default();
        self.tintin_puts2(&format!("#RECONNECTING TO '{host}:{port}'..."), Some(idx));
        self.events.push(EngineEvent::ConnectTcp {
            session_name: name.to_string(),
            host,
            port,
        });
        true
    }

    /// Submit a complete user input line to the active session.
    pub fn submit_input(&mut self, raw_input: &str) {
        self.submit_input_for_session(None, raw_input);
    }

    /// Submit a complete user input line targeted to a specific named session (or active session
    /// when `session_name` is `None`) without switching `active_session`.
    /// Handles history expansion/recording, password echo suppression, pale-yellow local echo,
    /// and full `parse_input` dispatch.
    pub fn submit_input_for_session(&mut self, session_name: Option<&str>, raw_input: &str) {
        let target_ses = match session_name {
            Some(name) => self.find_session_index(name),
            None => self.active_session,
        };
        let password_mode = self.is_password_mode_for(target_ses);
        let mut command = raw_input.to_string();

        if !password_mode {
            if let Some(idx) = target_ses {
                let same_as_last = self.sessions[idx]
                    .history
                    .front()
                    .is_some_and(|h| h == &command);
                if !command.is_empty() && !same_as_last {
                    command = self.sessions[idx].expand_and_record_history(&command);
                }
            }
            if !command.is_empty() {
                self.prev_command = command.clone();
            }
            // Soft pale yellow local echo for sent commands (`\x1b[99m` restores prior ANSI state).
            let echoed = if command.is_empty() {
                "\r\n".to_string()
            } else {
                format!("{USER_INPUT_ECHO_ANSI}{command}{ECHO_RESET_ANSI}\r\n")
            };
            if self.splitting {
                self.show_in_window(&format!("{echoed}> "), WIN_INPUT);
            } else {
                self.echo_main(&echoed, target_ses);
                if let Some(idx) = target_ses.filter(|&i| i < self.sessions.len()) {
                    self.sessions[idx].prompt_unterminated = false;
                }
            }
        } else {
            self.term_echoing = true;
            if let Some(idx) = target_ses {
                if let Some(ses) = self.sessions.get_mut(idx) {
                    ses.hide_input = false;
                    ses.prompt_unterminated = false;
                }
            }
            if !self.splitting {
                self.echo_main("\r\n", target_ses);
            }
        }

        self.parse_input(&command, target_ses);
    }

    /// Dispatch a WinTin special key macro for a specific session (or active session).
    pub fn trigger_key_macro_for_session(&mut self, session_name: Option<&str>, vk_name: &str) -> bool {
        let target_ses = match session_name {
            Some(name) => self.find_session_index(name),
            None => self.active_session,
        };
        let body = {
            let aliases = target_ses
                .and_then(|i| self.sessions.get(i))
                .map(|s| &s.aliases)
                .unwrap_or(&self.common.aliases);
            aliases
                .search_begin(vk_name, ListMode::Alpha)
                .map(|n| n.right.clone())
        };

        if let Some(cmd) = body {
            self.parse_input(&cmd, target_ses);
            true
        } else {
            false
        }
    }

    /// Dispatch a WinTin special key macro (e.g. `"VK_F1"`, `"VK_NUMPAD8"`, `"VK_PGUP"`).
    /// Faithful port of `MAIN.C::tinspecchar`. Returns `true` if a macro alias matched and ran.
    pub fn trigger_key_macro(&mut self, vk_name: &str) -> bool {
        self.trigger_key_macro_for_session(None, vk_name)
    }

    /// Tab-complete the last word of `input` against `tab_words` (`MAIN.C::do_tab_complete`),
    /// optionally falling back to aliases/commands/recent buffer words if `extended` is true.
    pub fn tab_complete(&self, input: &str, extended: bool) -> Option<String> {
        let (prefix_part, word) = match input.rfind(' ') {
            Some(pos) => (&input[..=pos], &input[pos + 1..]),
            None => ("", input),
        };
        if word.is_empty() {
            return None;
        }

        for candidate in &self.tab_words {
            if candidate.starts_with(word) && candidate != word {
                return Some(format!("{prefix_part}{candidate}"));
            }
        }

        if extended {
            // Check session/common alias names.
            let aliases = self
                .active_session()
                .map(|s| &s.aliases)
                .unwrap_or(&self.common.aliases);
            for node in aliases.iter() {
                if node.left.starts_with(word) && node.left != word {
                    return Some(format!("{prefix_part}{}", node.left));
                }
            }
        }
        None
    }

    /// Return all tab completion candidates matching the trailing word of `input`.
    pub fn tab_candidates(&self, input: &str) -> Vec<String> {
        let word = match input.rfind(' ') {
            Some(pos) => &input[pos + 1..],
            None => input,
        };
        if word.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<String> = self
            .tab_words
            .iter()
            .filter(|w| w.starts_with(word))
            .cloned()
            .collect();

        let aliases = self
            .active_session()
            .map(|s| &s.aliases)
            .unwrap_or(&self.common.aliases);
        for node in aliases.iter() {
            if node.left.starts_with(word) && !matches.contains(&node.left) {
                matches.push(node.left.clone());
            }
        }
        matches
    }

    /// Advance the 1-second ticker clock (`MAIN.C::tintick`).
    /// Pass `now_secs` explicitly in tests, or use `tick_now()` in production.
    pub fn tick_at(&mut self, now_secs: u64) {
        if self.last_tick_sec == now_secs {
            return;
        }
        self.last_tick_sec = now_secs;

        let tick_size = self.config.tick_size.max(1);
        let elapsed = now_secs.saturating_sub(self.tick_origin_secs);
        self.sec_to_tick = tick_size - (elapsed % tick_size);

        let is_tick = self.sec_to_tick == tick_size;
        let is_minus_10 = tick_size > 10 && self.sec_to_tick == 10;
        let is_plus_10 = tick_size > 10 && self.sec_to_tick == (tick_size - 10);

        if is_tick || is_minus_10 || is_plus_10 {
            let msg = if is_tick {
                "#TICK!!!"
            } else if is_minus_10 {
                "#TICK-10"
            } else {
                "#TICK+10"
            };
            let ticked_indices: Vec<usize> = self
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| s.tickstatus)
                .map(|(i, _)| i)
                .collect();
            for idx in ticked_indices {
                self.tintin_puts(msg, Some(idx));
            }
        }
    }

    pub fn tick_now(&mut self) {
        self.tick_at(current_unix_secs());
    }

    /// Process raw incoming TCP bytes from a MUD session (`NET.C` + `MAIN.C::read_mud`).
    pub fn feed_mud_bytes(&mut self, session_name: &str, raw_bytes: &[u8]) {
        let Some(ses_idx) = self.find_session_index(session_name) else {
            return;
        };

        let telnet_events = self.sessions[ses_idx].telnet.process_bytes(raw_bytes);
        let mut text_chunk = String::new();
        let mut saw_prompt_signal = false;

        for ev in telnet_events {
            match ev {
                TelnetEvent::Data(bytes) => {
                    // Decode UTF-8 lossily, preserving classic CP1252/Latin-1 bytes cleanly when invalid UTF-8.
                    match std::str::from_utf8(&bytes) {
                        Ok(s) => text_chunk.push_str(s),
                        Err(_) => {
                            for b in bytes {
                                text_chunk.push(b as char);
                            }
                        }
                    }
                }
                TelnetEvent::SendRaw(reply) => {
                    self.events.push(EngineEvent::SendRaw {
                        session_name: session_name.to_string(),
                        bytes: reply,
                    });
                }
                TelnetEvent::ServerEcho(suppress_local) => {
                    self.sessions[ses_idx].hide_input = suppress_local;
                    if self.active_session == Some(ses_idx) {
                        self.term_echoing = !suppress_local;
                    }
                }
                TelnetEvent::PromptSignal => {
                    saw_prompt_signal = true;
                }
            }
        }

        if !text_chunk.is_empty() || saw_prompt_signal {
            // Flush trailing unterminated prompt lines unless this was a full saturated
            // 4096-byte TCP read chunk (matching MAIN.C's `more_coming` behavior so prompts
            // without CRLF/GA appear immediately and trigger password detection).
            let flush_trailing = saw_prompt_signal || raw_bytes.len() < 4096;
            self.process_mud_text(ses_idx, &text_chunk, flush_trailing, saw_prompt_signal);
        }
    }

    /// Process already-decoded MUD text (also convenient for tests).
    pub fn feed_mud_text(&mut self, session_name: &str, text: &str) {
        if let Some(ses_idx) = self.find_session_index(session_name) {
            self.process_mud_text(ses_idx, text, true, false);
        }
    }

    fn process_mud_text(
        &mut self,
        ses_idx: usize,
        incoming: &str,
        flush_trailing: bool,
        saw_prompt_signal: bool,
    ) {
        let ses_id = self.sessions[ses_idx].id;

        // Log ANSI-stripped output if logging is active (`MAIN.C:664-680`).
        if let Some(log) = self.sessions[ses_idx].logfile.as_mut() {
            let no_cr: String = incoming.chars().filter(|&c| c != '\r').collect();
            let clean = strip_ansi_cow(&no_cr);
            let _ = log.write_all(clean.as_bytes());
        }

        let wrap_length = self.config.wrap_length.max(10);
        let mut combined = std::mem::take(&mut self.sessions[ses_idx].partial_line);
        combined.push_str(incoming);

        let mut output_accum = String::with_capacity(combined.len() + 64);
        let mut current_line = String::new();
        let mut vis_len = 0usize;
        let bytes = combined.as_bytes();
        let mut i = 0usize;

        while i < bytes.len() {
            let b = bytes[i];

            if b == 0x1b {
                if i + 1 == bytes.len() {
                    // Bare trailing ESC at chunk boundary: save in partial_line for next chunk.
                    current_line.push('\x1b');
                    break;
                }
                if bytes[i + 1] == b'[' {
                    // Consume complete CSI sequence atomically so ANSI codes never split across wraps.
                    let start = i;
                    i += 2;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_digit() || bytes[i] == b';' || bytes[i] == b'?')
                    {
                        i += 1;
                    }
                    if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                        current_line.push_str(&combined[start..i]);
                        continue;
                    } else {
                        // Partial escape sequence at end of chunk: save in partial_line for next packet!
                        current_line.push_str(&combined[start..]);
                        break;
                    }
                }
            }

            if b == 0x07 {
                // BEL character (`MAIN.C:722-727`).
                self.events.push(EngineEvent::Bell);
                i += 1;
                continue;
            }

            if b == b'\r' || b == b'\n' {
                // Complete line terminated by CRLF / LF / CR.
                if b == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                } else if b == b'\n' && i + 1 < bytes.len() && bytes[i + 1] == b'\r' {
                    i += 2;
                } else {
                    i += 1;
                }

                let Some(cur_idx) = self.find_session_by_id(ses_id) else {
                    break;
                };
                if let Some(processed) = self.do_one_line(current_line, cur_idx, ses_id) {
                    output_accum.push_str(&processed);
                    output_accum.push_str("\r\n");
                }
                self.drain_action_echoes_into(&mut output_accum, false);
                current_line = String::new();
                vis_len = 0;
                continue;
            }

            let ch = combined[i..].chars().next().unwrap();
            current_line.push(ch);
            i += ch.len_utf8();
            vis_len += 1;

            if vis_len > wrap_length {
                // Word-wrap at last space outside ANSI codes (`MAIN.C:733-760`).
                let split_idx = find_word_wrap_split(&current_line);
                let (head, tail) = if let Some(sp) = split_idx {
                    (current_line[..sp].to_string(), current_line[sp..].to_string())
                } else {
                    (std::mem::take(&mut current_line), String::new())
                };

                let Some(cur_idx) = self.find_session_by_id(ses_id) else {
                    break;
                };
                if let Some(processed) = self.do_one_line(head, cur_idx, ses_id) {
                    output_accum.push_str(&processed);
                    output_accum.push_str("\r\n");
                }
                self.drain_action_echoes_into(&mut output_accum, false);
                current_line = tail;
                vis_len = strip_ansi_cow(&current_line).chars().count();
            }
        }

        let mut ended_with_unterminated_prompt = false;
        if !current_line.is_empty() {
            if let Some(cur_idx) = self.find_session_by_id(ses_id) {
                if flush_trailing && !has_trailing_partial_ansi(&current_line) {
                    if let Some(processed) = self.do_one_line(current_line, cur_idx, ses_id) {
                        let is_prompt =
                            saw_prompt_signal || looks_like_prompt(&strip_ansi_cow(&processed));
                        output_accum.push_str(&processed);
                        if !self.pending_action_echoes.is_empty() {
                            // Action triggered on an unterminated prompt line: drop down a line
                            // before echoing the pale-orange action command.
                            self.drain_action_echoes_into(&mut output_accum, true);
                        } else if is_prompt {
                            ended_with_unterminated_prompt = true;
                        }
                    } else {
                        self.drain_action_echoes_into(&mut output_accum, false);
                    }
                } else {
                    self.sessions[cur_idx].partial_line = current_line;
                }
            }
        }

        if output_accum.is_empty() {
            return;
        }

        if let Some(cur_idx) = self.find_session_by_id(ses_id) {
            let is_active = self.active_session == Some(cur_idx);
            let is_snooped = self.sessions[cur_idx].snoopstatus;

            // If the previous chunk left an unterminated prompt (e.g. `Exits:NEU> `) on the
            // current terminal line and new MUD output arrives without a leading newline,
            // drop down a line so server output never glues onto the prompt.
            if self.sessions[cur_idx].prompt_unterminated
                && !output_accum.starts_with('\r')
                && !output_accum.starts_with('\n')
                && self.sessions[cur_idx]
                    .buffer
                    .current()
                    .is_some_and(|l| !l.plain.is_empty())
            {
                output_accum.insert_str(0, "\r\n");
            }
            self.sessions[cur_idx].prompt_unterminated = ended_with_unterminated_prompt;

            // Always update the session's own buffer so background tabs and detached windows stay live.
            self.conio_for_session(&output_accum, Some(cur_idx));

            if !is_active {
                if is_snooped {
                    self.snoop_output(&output_accum, cur_idx);
                } else {
                    let new_lines = output_accum.matches('\n').count().max(1);
                    self.sessions[cur_idx].unread_lines += new_lines;
                }
            }
        } else {
            // Session was closed mid-chunk (e.g. by `#zap` trigger); still display any prior lines.
            self.conio(&output_accum);
        }
    }

    /// Process a single MUD line through BPP, MSP, pre/post-sub actions, antisub/sub/gag,
    /// mapper capture, `#capture`, and `#highlight` (`MAIN.C::do_one_line`).
    /// Returns `None` if the line was gagged (`"."`) or consumed by BPP.
    fn do_one_line(&mut self, mut line: String, mut ses_idx: usize, ses_id: u64) -> Option<String> {
        let mut plain = strip_ansi_cow(&line).into_owned();
        if plain.is_empty() {
            return Some(line);
        }

        // BPP Smart Client packet framing (`MAIN.C:886-911`).
        // Fixed bug: only return early when line is actually part of a BPP block!
        if self.config.bpp_mode {
            if plain.starts_with("BPP") {
                if self.sessions[ses_idx].in_bpp_packet {
                    let block = std::mem::take(&mut self.sessions[ses_idx].bpp_lines);
                    self.sessions[ses_idx].bpp.parse_block(&block);
                    self.sessions[ses_idx].in_bpp_packet = false;
                } else {
                    self.sessions[ses_idx].bpp_lines.clear();
                    self.sessions[ses_idx].in_bpp_packet = true;
                }
                return None;
            } else if self.sessions[ses_idx].in_bpp_packet {
                if self.sessions[ses_idx].bpp_lines.len() < MAX_BPP_LINES - 1 {
                    self.sessions[ses_idx].bpp_lines.push(plain);
                }
                return None;
            }
        }

        // MUD Sound Protocol (`!!SOUND`, `!!MUSIC`)
        if self.config.msp_active
            && (plain.contains("!!SOUND(") || plain.contains("!!MUSIC("))
        {
            let msp_actions = process_msp_line(
                &mut line,
                &mut self.msp_state,
                self.config.msp_require_newline,
                self.config.msp_echo,
                &self.config.msp_dir,
            );
            for act in msp_actions {
                if let MspAction::DebugEcho(ref msg) = act {
                    self.tintin_puts2(msg, Some(ses_idx));
                }
                self.events.push(EngineEvent::Msp(act));
            }
            plain = strip_ansi_cow(&line).into_owned();
        }

        // Pre-substitution actions (when `!presub`).
        if !self.config.presub && !self.sessions[ses_idx].ignore {
            let prev_in_mud = self.in_mud_line;
            let prev_echo_ses = self.action_echo_ses_id;
            self.in_mud_line = true;
            self.action_echo_ses_id = Some(ses_id);
            self.check_all_actions(&plain, Some(ses_idx));
            self.in_mud_line = prev_in_mud;
            self.action_echo_ses_id = prev_echo_ses;
            ses_idx = match self.find_session_by_id(ses_id) {
                Some(i) => i,
                None => {
                    self.pending_action_echoes.clear();
                    return None;
                }
            };
        }

        // Substitutes & Gags (when `!togglesubs` and session has substitutes).
        let mut sub_changed = false;
        if !self.config.togglesubs
            && !self.sessions[ses_idx].subs.is_empty()
            && !self.check_antisub(&plain, ses_idx)
        {
            if self.apply_subs(&mut line, ses_idx) {
                sub_changed = true;
            } else if line.as_bytes().contains(&0x1b) {
                let mut plain_copy = plain.clone();
                if self.apply_subs(&mut plain_copy, ses_idx) {
                    line = plain_copy;
                    sub_changed = true;
                }
            }
        }

        // Gagged line check (`line == "."`).
        if line == "." {
            return None;
        }

        if sub_changed {
            plain = strip_ansi_cow(&line).into_owned();
        }

        // `#winmap` room capture.
        if self.mapper.active {
            self.mapper.capture_line(&plain);
        }

        // `#capture` variable collection (`MAIN.C:960-1002`).
        self.process_captures(&plain, ses_idx);

        // Post-substitution actions (when `presub`).
        if self.config.presub && !self.sessions[ses_idx].ignore {
            let prev_in_mud = self.in_mud_line;
            let prev_echo_ses = self.action_echo_ses_id;
            self.in_mud_line = true;
            self.action_echo_ses_id = Some(ses_id);
            self.check_all_actions(&plain, Some(ses_idx));
            self.in_mud_line = prev_in_mud;
            self.action_echo_ses_id = prev_echo_ses;
            ses_idx = match self.find_session_by_id(ses_id) {
                Some(i) => i,
                None => {
                    self.pending_action_echoes.clear();
                    return None;
                }
            };
        }

        // `#highlight` — zero-clone O(1) swap of `highs` and `myvars`.
        if !self.sessions[ses_idx].highs.is_empty() {
            let elapsed = self.elapsed_secs();
            let highs = std::mem::take(&mut self.sessions[ses_idx].highs);
            let mut myvars = std::mem::take(&mut self.sessions[ses_idx].myvars);
            apply_highlights(&mut line, &highs, &mut self.action_vars, |pat| {
                substitute_myvars_cow(pat, &mut myvars, elapsed)
            });
            self.sessions[ses_idx].highs = highs;
            self.sessions[ses_idx].myvars = myvars;
        }

        Some(line)
    }

    fn process_captures(&mut self, plain: &str, ses_idx: usize) {
        if ses_idx >= self.sessions.len() || self.sessions[ses_idx].captures.is_empty() {
            return;
        }
        let elapsed = self.elapsed_secs();
        let captures = std::mem::take(&mut self.sessions[ses_idx].captures);
        let mut to_delete = Vec::new();

        for cap in captures.iter() {
            let mut overflowed = false;
            if let Some(var_node) = self.sessions[ses_idx].myvars.search_exact_mut(&cap.left) {
                let new_len = var_node.right.len() + plain.len() + 2;
                if new_len < 65_536 {
                    if !var_node.right.is_empty() {
                        var_node.right.push_str(", ");
                    }
                    var_node.right.push_str(plain);
                } else {
                    overflowed = true;
                }
            } else {
                self.sessions[ses_idx]
                    .myvars
                    .insert(cap.left.clone(), plain.to_string(), "0", ListMode::Alpha);
                self.counters.vars += 1;
            }

            let expanded =
                substitute_myvars_cow(&cap.right, &mut self.sessions[ses_idx].myvars, elapsed);
            let ended = check_one_action_with_pattern(
                plain,
                &expanded,
                &cap.right,
                &mut self.action_vars,
            );
            if overflowed {
                if self.config.echo {
                    self.tintin_debug("capture buffer overflow!", Some(ses_idx));
                }
                to_delete.push(cap.left.clone());
            } else if ended {
                to_delete.push(cap.left.clone());
            }
        }

        self.sessions[ses_idx].captures = captures;
        for key in to_delete {
            self.sessions[ses_idx].captures.delete_exact(&key);
        }
    }

    fn check_antisub(&mut self, plain: &str, ses_idx: usize) -> bool {
        if self.sessions[ses_idx].antisubs.is_empty() {
            return false;
        }
        let elapsed = self.elapsed_secs();
        let antisubs = std::mem::take(&mut self.sessions[ses_idx].antisubs);
        let mut matched = false;
        for node in antisubs.iter() {
            let expanded =
                substitute_myvars_cow(&node.left, &mut self.sessions[ses_idx].myvars, elapsed);
            if check_one_action_with_pattern(plain, &expanded, &node.left, &mut self.action_vars) {
                matched = true;
                break;
            }
        }
        self.sessions[ses_idx].antisubs = antisubs;
        matched
    }

    fn apply_subs(&mut self, line: &mut String, ses_idx: usize) -> bool {
        if self.sessions[ses_idx].subs.is_empty() {
            return false;
        }
        let elapsed = self.elapsed_secs();
        let subs = std::mem::take(&mut self.sessions[ses_idx].subs);
        let mut matched_any = false;
        for node in subs.iter() {
            let expanded =
                substitute_myvars_cow(&node.left, &mut self.sessions[ses_idx].myvars, elapsed);
            if check_one_action_with_pattern(line, &expanded, &node.left, &mut self.action_vars) {
                let stage1 = substitute_vars_cow(&node.right, &self.action_vars);
                *line =
                    substitute_myvars(&stage1, &mut self.sessions[ses_idx].myvars, elapsed);
                matched_any = true;
            }
        }
        self.sessions[ses_idx].subs = subs;
        matched_any
    }

    /// Check all actions for `ses_idx` (or `common_actions` when `None`) against `line`.
    /// Zero heap allocations when no action matches; safe against `#unaction`/`#zap` mid-scan.
    pub fn check_all_actions(&mut self, line: &str, ses_idx: Option<usize>) {
        if self.parse_depth >= MAX_PARSE_DEPTH {
            if self.config.echo {
                self.tintin_debug("#Action recursion limit reached; halting loop.", ses_idx);
            }
            return;
        }

        if ses_idx.is_some()
            && ses_idx == self.active_session
            && line.contains(PROMPT_FOR_PW_TEXT)
            && check_one_action_with_pattern(
                line,
                PROMPT_FOR_PW_TEXT,
                PROMPT_FOR_PW_TEXT,
                &mut self.action_vars,
            )
        {
            self.term_echoing = false;
            if let Some(i) = ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.hide_input = true;
                }
            }
        }

        let ses_id = match ses_idx {
            Some(i) if i < self.sessions.len() => Some(self.sessions[i].id),
            None => None,
            _ => return,
        };

        let elapsed = self.elapsed_secs();
        let mut idx = 0usize;

        loop {
            // Re-resolve session index cleanly in case a fired action closed another session.
            let cur_ses_idx = match ses_id {
                Some(id) => match self.find_session_by_id(id) {
                    Some(i) => Some(i),
                    None => return,
                },
                None => None,
            };

            let (list_len, initial_rev) = match cur_ses_idx {
                Some(i) => (self.sessions[i].actions.len(), self.sessions[i].actions.revision()),
                None => (self.common.actions.len(), self.common.actions.revision()),
            };

            if idx >= list_len {
                break;
            }

            // Test pattern with zero-clone O(1) swap of `myvars` only if pattern has `$`.
            let matched_info = match cur_ses_idx {
                Some(i) => {
                    let s = &mut self.sessions[i];
                    let node = &s.actions.as_slice()[idx];
                    let expanded: Cow<'_, str> =
                        substitute_myvars_cow(&node.left, &mut s.myvars, elapsed);
                    test_action_pattern(line, &expanded).map(|caps| {
                        (
                            node.left.clone(),
                            node.right.clone(),
                            expanded.into_owned(),
                            caps,
                        )
                    })
                }
                None => {
                    let node = &self.common.actions.as_slice()[idx];
                    let expanded: Cow<'_, str> =
                        substitute_myvars_cow(&node.left, &mut self.common.myvars, elapsed);
                    test_action_pattern(line, &expanded).map(|caps| {
                        (
                            node.left.clone(),
                            node.right.clone(),
                            expanded.into_owned(),
                            caps,
                        )
                    })
                }
            };

            if let Some((left, right, expanded, caps)) = matched_info {
                apply_captures(line, &expanded, &left, &caps, &mut self.action_vars);
                let cmd = self.prepare_actionalias(&right, cur_ses_idx);
                if self.config.echo && cur_ses_idx == self.active_session {
                    self.tintin_debug(
                        &format!("action: {{{left}}} {{{cmd}}} triggered by {line}"),
                        cur_ses_idx,
                    );
                }
                self.in_action_depth += 1;
                self.parse_input(&cmd, cur_ses_idx);
                self.in_action_depth -= 1;

                // If the action list was mutated (e.g. `#unaction` or `#zap`), verify node survival.
                let new_ses_idx = match ses_id {
                    Some(id) => match self.find_session_by_id(id) {
                        Some(i) => Some(i),
                        None => return,
                    },
                    None => None,
                };
                let (new_rev, still_present) = match new_ses_idx {
                    Some(i) => (
                        self.sessions[i].actions.revision(),
                        self.sessions[i].actions.search_exact(&left).is_some(),
                    ),
                    None => (
                        self.common.actions.revision(),
                        self.common.actions.search_exact(&left).is_some(),
                    ),
                };
                if new_rev != initial_rev && !still_present {
                    return;
                }
            }

            idx += 1;
        }
    }

    fn drain_action_echoes_into(&mut self, output_accum: &mut String, leading_newline: bool) {
        if self.pending_action_echoes.is_empty() {
            return;
        }
        if leading_newline && !output_accum.ends_with('\n') {
            output_accum.push_str("\r\n");
        }
        for echo in self.pending_action_echoes.drain(..) {
            output_accum.push_str(&echo);
            output_accum.push_str("\r\n");
        }
    }

    fn expand_session_vars(&mut self, text: &str, ses_idx: Option<usize>, elapsed: u64) -> String {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                substitute_myvars(text, &mut self.sessions[i].myvars, elapsed)
            }
            _ => substitute_myvars(text, &mut self.common.myvars, elapsed),
        }
    }

    pub fn prepare_actionalias(&mut self, text: &str, ses_idx: Option<usize>) -> String {
        let stage1 = substitute_vars(text, &self.action_vars);
        let elapsed = self.elapsed_secs();
        self.expand_session_vars(&stage1, ses_idx, elapsed)
    }

    /// Parse and execute a WinTin input line (`PARSE.C::parse_input`).
    /// Returns the resulting active/target session index.
    pub fn parse_input(&mut self, input: &str, mut ses_idx: Option<usize>) -> Option<usize> {
        if self.parse_depth >= MAX_PARSE_DEPTH {
            self.tintin_debug(
                "#Maximum command recursion depth reached (check for recursive #alias/#action).",
                ses_idx,
            );
            return ses_idx;
        }
        self.parse_depth += 1;
        let result = self.parse_input_inner(input, &mut ses_idx);
        self.parse_depth -= 1;
        result
    }

    fn parse_input_inner(&mut self, input: &str, ses_idx: &mut Option<usize>) -> Option<usize> {
        if !self.term_echoing && self.active_session == *ses_idx {
            self.term_echoing = true;
            if let Some(i) = *ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.hide_input = false;
                }
            }
        }

        if input.is_empty() {
            if let Some(i) = *ses_idx {
                self.write_line_mud("", i);
            } else {
                self.write_com_arg_mud("", "", None);
            }
            return *ses_idx;
        }

        // `#verbatim` always works even when verbatim mode is active (`PARSE.C:33-37`).
        if let Some(after_char) = input.strip_prefix(self.config.tintin_char) {
            if is_abrev(after_char, "verbatim") {
                self.cmd_verbatim();
                return *ses_idx;
            }
        }

        if self.config.verbatim {
            if let Some(i) = *ses_idx {
                self.write_line_mud(input, i);
                return *ses_idx;
            }
        }

        if let Some(raw) = input.strip_prefix(self.config.verbatim_char) {
            if let Some(i) = *ses_idx {
                self.write_line_mud(raw, i);
            } else {
                self.write_com_arg_mud("", "", None);
            }
            return *ses_idx;
        }

        let elapsed = self.elapsed_secs();
        let substituted = self.expand_session_vars(input, *ses_idx, elapsed);
        let mut rest = substituted.as_str();

        while !rest.is_empty() {
            if let Some(after_semi) = rest.strip_prefix(';') {
                rest = after_semi;
            }
            let (command, after_cmd) = get_arg_stop_spaces(rest);
            let (arg, after_arg) = get_arg_all(after_cmd);
            rest = after_arg;

            if command.is_empty() && arg.is_empty() {
                continue;
            }

            if let Some(tin_cmd) = command.strip_prefix(self.config.tintin_char) {
                *ses_idx = self.parse_tintin_command(tin_cmd, &arg, *ses_idx);
            } else if let Some(alias_right) = self.lookup_alias(&command, *ses_idx) {
                bind_alias_args(&alias_right, &arg, &mut self.action_vars);
                let mut new_cmd = self.prepare_actionalias(&alias_right, *ses_idx);
                if new_cmd == alias_right && !arg.is_empty() {
                    new_cmd.push(' ');
                    new_cmd.push_str(&arg);
                }
                *ses_idx = self.parse_input(&new_cmd, *ses_idx);
            } else if self.config.speedwalk && arg.is_empty() && is_speedwalk_dirs(&command) {
                self.do_speedwalk(&command, *ses_idx);
            } else {
                let (clean_arg, _) = get_arg_with_spaces(&arg);
                self.write_com_arg_mud(&command, &clean_arg, *ses_idx);
            }
        }

        *ses_idx
    }

    fn lookup_alias(&self, command: &str, ses_idx: Option<usize>) -> Option<String> {
        let aliases = match ses_idx {
            Some(i) if i < self.sessions.len() => &self.sessions[i].aliases,
            _ => &self.common.aliases,
        };
        aliases
            .search_begin(command, ListMode::Alpha)
            .map(|n| n.right.clone())
    }

    fn do_speedwalk(&mut self, dirs: &str, ses_idx: Option<usize>) {
        let steps = expand_speedwalk(dirs);
        for dir in steps {
            let mut s = [0u8; 4];
            let dir_str = dir.encode_utf8(&mut s);
            self.write_com_arg_mud(dir_str, "", ses_idx);
            if self.mapper.active {
                if let Some(full) = full_dir(dir) {
                    self.mapper.record_move(full);
                }
            }
        }
    }

    /// Dispatch a `#command` (`PARSE.C::parse_tintin_command`).
    fn parse_tintin_command(
        &mut self,
        command: &str,
        arg: &str,
        ses_idx: Option<usize>,
    ) -> Option<usize> {
        // 1. Check `#<sessionname> [command]`
        if let Some(target_idx) = self.find_session_index(command) {
            if !arg.is_empty() {
                let (clean_arg, _) = get_arg_with_spaces(arg);
                self.parse_input(&clean_arg, Some(target_idx));
                return ses_idx;
            } else {
                self.active_session = Some(target_idx);
                self.sessions[target_idx].unread_lines = 0;
                self.tintin_puts(&format!("#SESSION '{command}' ACTIVATED."), Some(target_idx));
                return Some(target_idx);
            }
        }

        // 2. Check `#<number> <command>` repetition
        if command.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            let count: i64 = command.parse().unwrap_or(0);
            if count > 0 {
                let (body, _, unmatched) = get_arg_in_braces(arg, true);
                if unmatched {
                    self.tintin_puts2("#Unmatched braces error!", None);
                }
                let mut cur_ses = ses_idx;
                let capped = (count as usize).min(10_000);
                for _ in 0..capped {
                    cur_ses = self.parse_input(&body, cur_ses);
                }
                return cur_ses;
            } else {
                self.tintin_puts("#YEAH RIGHT! GO REPEAT THAT YOURSELF DUDE.", ses_idx);
                return ses_idx;
            }
        }

        if self.config.echo {
            self.tintin_debug(&format!("parsing: {command} {arg}"), ses_idx);
        }

        if command.is_empty() {
            self.tintin_puts("#UNKNOWN TINTIN-COMMAND.", ses_idx);
            return ses_idx;
        }

        if is_abrev(command, "action") {
            self.cmd_action(arg, ses_idx);
        } else if is_abrev(command, "alias") {
            self.cmd_alias(arg, ses_idx);
        } else if is_abrev(command, "all") {
            return self.cmd_all(arg, ses_idx);
        } else if is_abrev(command, "antisubstitute") {
            self.cmd_antisub(arg, ses_idx);
        } else if is_abrev(command, "append") {
            self.cmd_append(arg, ses_idx);
        } else if is_abrev(command, "bell") {
            self.events.push(EngineEvent::Bell);
        } else if is_abrev(command, "boss") {
            self.cmd_boss();
        } else if is_abrev(command, "bpp") {
            self.cmd_bpp();
        } else if is_abrev(command, "capture") {
            self.cmd_capture(arg, ses_idx);
        } else if is_abrev(command, "char") {
            self.cmd_char(arg);
        } else if is_abrev(command, "cr") {
            if let Some(i) = ses_idx {
                self.write_line_mud("", i);
            }
        } else if is_abrev(command, "debug") {
            self.cmd_debug(arg, ses_idx);
        } else if is_abrev(command, "echo") {
            self.cmd_echo(arg, ses_idx);
        } else if is_abrev(command, "end") {
            self.cmd_end(command, ses_idx);
            if command == "end" {
                return None;
            }
        } else if is_abrev(command, "help") {
            self.cmd_help(arg, ses_idx);
        } else if is_abrev(command, "highlight") {
            self.cmd_highlight(arg, ses_idx);
        } else if is_abrev(command, "history") {
            self.cmd_history(ses_idx);
        } else if is_abrev(command, "if") {
            self.cmd_if(arg, ses_idx);
        } else if is_abrev(command, "ignore") {
            self.cmd_ignore(ses_idx);
        } else if is_abrev(command, "info") {
            self.cmd_info(ses_idx);
        } else if is_abrev(command, "killall") {
            self.cmd_killall(ses_idx);
        } else if is_abrev(command, "log") {
            self.cmd_log(arg, ses_idx);
        } else if is_abrev(command, "loop") {
            self.cmd_loop(arg, ses_idx);
        } else if is_abrev(command, "nop") {
            // Comment / no-op.
        } else if is_abrev(command, "map") {
            self.cmd_map(arg, ses_idx);
        } else if is_abrev(command, "match") {
            self.cmd_match(arg, ses_idx);
        } else if is_abrev(command, "math") {
            self.cmd_math(arg, ses_idx);
        } else if is_abrev(command, "mark") {
            self.cmd_mark(ses_idx);
        } else if is_abrev(command, "message") {
            self.cmd_message(arg, ses_idx);
        } else if is_abrev(command, "music") {
            self.cmd_music(arg, ses_idx);
        } else if is_abrev(command, "panel") {
            self.cmd_panel(arg, ses_idx);
        } else if is_abrev(command, "path") {
            self.cmd_path(ses_idx);
        } else if is_abrev(command, "pathdir") {
            self.cmd_pathdir(arg, ses_idx);
        } else if is_abrev(command, "presub") {
            self.cmd_presub(ses_idx);
        } else if is_abrev(command, "push") {
            self.cmd_push(arg, ses_idx);
        } else if is_abrev(command, "redraw") {
            self.cmd_redraw();
        } else if is_abrev(command, "return") {
            self.cmd_return(ses_idx);
        } else if is_abrev(command, "read") {
            return self.cmd_read(arg, ses_idx);
        } else if is_abrev(command, "readsrc") {
            return self.cmd_readsrc(arg, ses_idx);
        } else if is_abrev(command, "remove") {
            self.cmd_remove(arg, ses_idx);
        } else if is_abrev(command, "rnd") {
            self.cmd_rnd(arg, ses_idx);
        } else if is_abrev(command, "savepath") {
            self.cmd_savepath(arg, ses_idx);
        } else if is_abrev(command, "select") {
            self.cmd_select(arg, ses_idx);
        } else if is_abrev(command, "session") {
            return self.cmd_session(arg, ses_idx);
        } else if is_abrev(command, "showme") {
            self.cmd_showme(arg, ses_idx);
        } else if is_abrev(command, "snoop") {
            self.cmd_snoop(arg, ses_idx);
        } else if is_abrev(command, "sound") {
            self.cmd_sound(arg, ses_idx);
        } else if is_abrev(command, "speedwalk") {
            self.cmd_speedwalk(arg, ses_idx);
        } else if is_abrev(command, "split") {
            self.cmd_split();
        } else if is_abrev(command, "tabadd") {
            self.cmd_tabadd(arg);
        } else if is_abrev(command, "tabdelete") {
            self.cmd_tabdelete(arg);
        } else if is_abrev(command, "tablist") {
            self.cmd_tablist();
        } else if is_abrev(command, "tabread") {
            self.cmd_tabread(arg, ses_idx);
        } else if is_abrev(command, "tabwrite") {
            self.cmd_tabwrite(arg, ses_idx);
        } else if is_abrev(command, "textin") {
            self.cmd_textin(arg, ses_idx);
        } else if is_abrev(command, "substitute") {
            self.cmd_substitute(arg, ses_idx);
        } else if is_abrev(command, "gag") {
            let trimmed = space_out(arg);
            let gag_arg = if trimmed.starts_with('{') {
                format!("{trimmed} .")
            } else {
                format!("{{{trimmed}}} .")
            };
            self.cmd_substitute(&gag_arg, ses_idx);
        } else if is_abrev(command, "tick") {
            self.cmd_tick(ses_idx);
        } else if is_abrev(command, "tickoff") {
            self.cmd_tickoff(ses_idx);
        } else if is_abrev(command, "tickon") {
            self.cmd_tickon(ses_idx);
        } else if is_abrev(command, "tickset") {
            self.cmd_tickset(arg, ses_idx);
        } else if is_abrev(command, "ticksize") {
            self.cmd_ticksize(arg, ses_idx);
        } else if is_abrev(command, "tolower") {
            self.cmd_case(arg, ses_idx, false);
        } else if is_abrev(command, "togglesubs") {
            self.cmd_togglesubs(ses_idx);
        } else if is_abrev(command, "toupper") {
            self.cmd_case(arg, ses_idx, true);
        } else if is_abrev(command, "unaction") {
            self.cmd_unaction(arg, ses_idx);
        } else if is_abrev(command, "unalias") {
            self.cmd_unalias(arg, ses_idx);
        } else if is_abrev(command, "unantisubstitute") {
            self.cmd_unantisub(arg, ses_idx);
        } else if is_abrev(command, "unhighlight") {
            self.cmd_unhighlight(arg, ses_idx);
        } else if is_abrev(command, "unsubstitute") || is_abrev(command, "ungag") {
            self.cmd_unsubstitute(arg, ses_idx);
        } else if is_abrev(command, "unpath") {
            self.cmd_unpath(ses_idx);
        } else if is_abrev(command, "update") {
            self.cmd_update(ses_idx);
        } else if is_abrev(command, "variable") {
            self.cmd_variable(arg, ses_idx);
        } else if is_abrev(command, "version") {
            self.cmd_version();
        } else if is_abrev(command, "unsplit") {
            self.cmd_unsplit();
        } else if is_abrev(command, "unvariable") {
            self.cmd_unvariable(arg, ses_idx);
        } else if is_abrev(command, "winmap") {
            self.cmd_winmap(arg, ses_idx);
        } else if is_abrev(command, "wizlist") {
            self.cmd_wizlist(ses_idx);
        } else if is_abrev(command, "write") {
            self.cmd_write(arg, ses_idx, false);
        } else if is_abrev(command, "writesession") {
            self.cmd_write(arg, ses_idx, true);
        } else if is_abrev(command, "zap") {
            return self.cmd_zap(ses_idx);
        } else if is_abrev(command, "openwin") {
            self.cmd_openwin(arg);
        } else {
            self.tintin_puts("#UNKNOWN TINTIN-COMMAND.", ses_idx);
        }

        ses_idx
    }

    // -------------------------------------------------------------------------
    // Output routing (`MAIN.C`: showinwin, keyio, conio, snoop, tintin_puts*)
    // -------------------------------------------------------------------------

    pub fn show_in_window(&mut self, text: &str, window_id: usize) {
        let id = if window_id < NUM_WINDOWS {
            window_id
        } else {
            WIN_MAIN
        };
        let was_closed = !self.windows[id].open;
        self.windows[id].open = true;
        let added = self.windows[id].buffer.append_str(text);
        if id != WIN_MAIN {
            self.windows[id].unread_lines += added.max(usize::from(!text.is_empty()));
        }
        if was_closed {
            self.events.push(EngineEvent::WindowOpened {
                id,
                title: self.windows[id].title.clone(),
            });
        }
    }

    fn echo_main(&mut self, text: &str, ses_idx: Option<usize>) {
        if let Some(idx) = ses_idx {
            if let Some(ses) = self.sessions.get_mut(idx) {
                ses.buffer.append_str(text);
            }
        }
        if ses_idx.is_none() || ses_idx == self.active_session {
            self.show_in_window(text, WIN_MAIN);
        }
    }

    pub fn conio(&mut self, text: &str) {
        self.conio_for_session(text, self.active_session);
    }

    pub fn conio_for_session(&mut self, text: &str, ses_idx: Option<usize>) {
        if !has_window_switch(text) {
            self.echo_main(text, ses_idx);
            return;
        }
        let chunks = split_window_switches(text);
        for chunk in chunks {
            if chunk.window == WIN_MAIN {
                self.echo_main(&chunk.text, ses_idx);
            } else {
                self.show_in_window(&chunk.text, chunk.window);
                if chunk.also_main {
                    self.echo_main(&chunk.text, ses_idx);
                }
            }
        }
    }

    fn snoop_output(&mut self, text: &str, ses_idx: usize) {
        let header = format!("{}% ", self.sessions[ses_idx].name);
        let mut out = String::from("\r\n");
        for line in text.split('\n') {
            let trimmed = line.trim_end_matches('\r');
            if !trimmed.is_empty() {
                out.push_str(&header);
                out.push_str(trimmed);
                out.push_str("\r\n");
            }
        }
        self.conio(&out);
    }

    pub fn tintin_puts(&mut self, text: &str, ses_idx: Option<usize>) {
        self.tintin_puts2(text, ses_idx);
        if ses_idx.is_some() {
            self.check_all_actions(text, ses_idx);
        }
    }

    pub fn tintin_puts2(&mut self, text: &str, ses_idx: Option<usize>) {
        if !self.puts_echoing {
            return;
        }
        let target = ses_idx.or(self.active_session);
        let needs_leading_nl = target
            .and_then(|idx| self.sessions.get(idx))
            .is_some_and(|ses| {
                ses.prompt_unterminated
                    && ses.buffer.current().is_some_and(|l| !l.plain.is_empty())
            });
        let line = if needs_leading_nl {
            format!("\r\n{text}\r\n")
        } else {
            format!("{text}\r\n")
        };
        if let Some(idx) = target.filter(|&i| i < self.sessions.len()) {
            self.sessions[idx].prompt_unterminated = false;
        }
        self.conio_for_session(&line, target);
    }

    pub fn tintin_debug(&mut self, text: &str, ses_idx: Option<usize>) {
        if (ses_idx == self.active_session || ses_idx.is_none()) && self.puts_echoing {
            self.show_in_window(&format!("{text}\r\n"), WIN_DEBUG);
        }
    }

    fn write_com_arg_mud(&mut self, command: &str, argument: &str, ses_idx: Option<usize>) {
        let Some(idx) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts(
                "#There's no active session. Use File/Connect to connect to your mud.",
                None,
            );
            return;
        };

        self.check_insert_path(command, idx);
        let line = if argument.is_empty() {
            command.to_string()
        } else {
            format!("{command} {argument}")
        };
        self.write_line_mud(&line, idx);
        if let Some(log) = self.sessions[idx].logfile.as_mut() {
            let _ = writeln!(log, "{line}");
        }
    }

    fn write_line_mud(&mut self, line: &str, ses_idx: usize) {
        if let Some(ses) = self.sessions.get(ses_idx) {
            let ses_name = ses.name.clone();
            let ses_id = ses.id;
            let is_password = ses.hide_input;
            self.events.push(EngineEvent::SendLine {
                session_name: ses_name,
                line: line.to_string(),
            });
            // Echo commands actually sent to the MUD by triggered `#action` rules in soft
            // pale orange (skips password prompts and silent `#var`/`#if`/`#panel` triggers).
            if self.in_action_depth > 0 && !is_password && !line.trim().is_empty() {
                let orange_echo = format!("{ACTION_ECHO_ANSI}{line}{ECHO_RESET_ANSI}");
                if self.in_mud_line && self.action_echo_ses_id == Some(ses_id) {
                    self.pending_action_echoes.push(orange_echo);
                } else {
                    self.echo_main(&format!("{orange_echo}\r\n"), Some(ses_idx));
                    self.sessions[ses_idx].prompt_unterminated = false;
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Helper accessors for session vs common lists
    // -------------------------------------------------------------------------

    fn get_braced_arg<'a>(&mut self, s: &'a str, with_spaces: bool) -> (String, &'a str) {
        let (val, rest, unmatched) = get_arg_in_braces(s, with_spaces);
        if unmatched {
            self.tintin_puts2("#Unmatched braces error!", None);
        }
        (val, rest)
    }

    // -------------------------------------------------------------------------
    // Individual WinTin commands
    // -------------------------------------------------------------------------

    fn cmd_action(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, rest) = self.get_braced_arg(rest, true);
        let (mut pr, _) = self.get_braced_arg(rest, true);
        if pr.is_empty() {
            pr = "5".to_string();
        }

        if left.is_empty() {
            self.tintin_puts2("#Defined actions:", ses_idx);
            let lines: Vec<String> = self
                .list_actions(ses_idx)
                .iter()
                .map(TinList::format_action_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if right.is_empty() {
            let matches: Vec<String> = self
                .list_actions(ses_idx)
                .search_wild(&left)
                .into_iter()
                .map(TinList::format_action_node)
                .collect();
            if matches.is_empty() {
                if self.config.mesvar_enabled(MessageCategory::Actions) {
                    self.tintin_puts("#That action is not defined.", ses_idx);
                }
            } else {
                for l in matches {
                    self.tintin_puts2(&l, ses_idx);
                }
            }
        } else {
            self.list_actions_mut(ses_idx)
                .upsert(left.clone(), right.clone(), pr.clone(), ListMode::Priority);
            self.counters.actions += 1;
            if self.config.mesvar_enabled(MessageCategory::Actions) {
                self.tintin_puts2(&format!("#Ok. {{{left}}} now triggers {{{right}}} @ {{{pr}}}"), ses_idx);
            }
        }
    }

    fn cmd_unaction(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_actions_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Actions) {
            if removed.is_empty() {
                self.tintin_puts2(&format!("#No match(es) found for {{{left}}}"), ses_idx);
            } else {
                for n in removed {
                    self.tintin_puts2(
                        &format!("#Ok. {{{}}} is no longer a trigger.", n.left),
                        ses_idx,
                    );
                }
            }
        }
    }

    fn cmd_alias(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts2("#Defined aliases:", ses_idx);
            let lines: Vec<String> = self
                .list_aliases(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if right.is_empty() {
            let matches: Vec<String> = self
                .list_aliases(ses_idx)
                .search_wild(&left)
                .into_iter()
                .map(TinList::format_node)
                .collect();
            if matches.is_empty() {
                if self.config.mesvar_enabled(MessageCategory::Aliases) {
                    self.tintin_puts2(&format!("#No match(es) found for {{{left}}}"), ses_idx);
                }
            } else {
                for l in matches {
                    self.tintin_puts2(&l, ses_idx);
                }
            }
        } else {
            self.list_aliases_mut(ses_idx)
                .upsert(left.clone(), right.clone(), "0", ListMode::Alpha);
            self.counters.aliases += 1;
            if self.config.mesvar_enabled(MessageCategory::Aliases) {
                self.tintin_puts2(&format!("#Ok. {{{left}}} aliases {{{right}}}."), ses_idx);
            }
        }
    }

    fn cmd_unalias(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_aliases_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Aliases) {
            if removed.is_empty() {
                self.tintin_puts2(&format!("#No match(es) found for {{{left}}}"), ses_idx);
            } else {
                for n in removed {
                    self.tintin_puts2(
                        &format!("#Ok. {{{}}} is no longer an alias.", n.left),
                        ses_idx,
                    );
                }
            }
        }
    }

    fn cmd_all(&mut self, arg: &str, ses_idx: Option<usize>) -> Option<usize> {
        if self.sessions.is_empty() {
            self.tintin_puts("BUT THERE ISN'T ANY SESSION AT ALL!", ses_idx);
            return ses_idx;
        }
        let (body, _) = self.get_braced_arg(arg, true);
        let names: Vec<String> = self.sessions.iter().map(|s| s.name.clone()).collect();
        for name in names {
            if let Some(i) = self.find_session_index(&name) {
                self.parse_input(&body, Some(i));
            }
        }
        ses_idx
    }

    fn cmd_antisub(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        if left.is_empty() {
            self.tintin_puts("#THESE ANTISUBSTITUTES HAVE BEEN DEFINED:", ses_idx);
            let lines: Vec<String> = self
                .list_antisubs(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else {
            self.list_antisubs_mut(ses_idx)
                .upsert(left.clone(), left.clone(), "0", ListMode::Alpha);
            self.counters.antisubs += 1;
            if self.config.mesvar_enabled(MessageCategory::Antisubstitutes) {
                self.tintin_puts2(
                    &format!("Ok. Any line with {{{left}}} will not be subbed."),
                    ses_idx,
                );
            }
        }
    }

    fn cmd_unantisub(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_antisubs_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Antisubstitutes) {
            if removed.is_empty() {
                self.tintin_puts2("#THAT ANTISUBSTITUTE IS NOT DEFINED.", ses_idx);
            } else {
                for n in removed {
                    self.tintin_puts2(
                        &format!("#Ok. Lines with {{{}}} will now be subbed.", n.left),
                        ses_idx,
                    );
                }
            }
        }
    }

    fn cmd_substitute(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts2("#THESE SUBSTITUTES HAVE BEEN DEFINED:", ses_idx);
            let lines: Vec<String> = self
                .list_subs(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if right.is_empty() {
            let matches: Vec<String> = self
                .list_subs(ses_idx)
                .search_wild(&left)
                .into_iter()
                .map(TinList::format_node)
                .collect();
            if matches.is_empty() {
                if self.config.mesvar_enabled(MessageCategory::Substitutes) {
                    self.tintin_puts2("#THAT SUBSTITUTE IS NOT DEFINED.", ses_idx);
                }
            } else {
                for l in matches {
                    self.tintin_puts2(&l, ses_idx);
                }
            }
        } else {
            self.list_subs_mut(ses_idx)
                .upsert(left.clone(), right.clone(), "0", ListMode::Alpha);
            self.counters.subs += 1;
            if self.config.mesvar_enabled(MessageCategory::Substitutes) {
                if right == "." {
                    self.tintin_puts2(&format!("#Ok. {{{left}}} is now gagged."), ses_idx);
                } else {
                    self.tintin_puts2(&format!("#Ok. {{{right}}} now replaces {{{left}}}."), ses_idx);
                }
            }
        }
    }

    fn cmd_unsubstitute(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_subs_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Substitutes) {
            if removed.is_empty() {
                self.tintin_puts2("#THAT SUBSTITUTE IS NOT DEFINED.", ses_idx);
            } else {
                for n in removed {
                    if n.right == "." {
                        self.tintin_puts2(
                            &format!("#Ok. {{{}}} is no longer gagged.", n.left),
                            ses_idx,
                        );
                    } else {
                        self.tintin_puts2(
                            &format!("#Ok. {{{}}} is no longer substituted.", n.left),
                            ses_idx,
                        );
                    }
                }
            }
        }
    }

    fn cmd_highlight(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts("#THESE HIGHLIGHTS HAVE BEEN DEFINED:", ses_idx);
            let lines: Vec<String> = self
                .list_highs(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if is_valid_highlight_spec(&left) {
            // Note: WinTin stores pattern in `left`, color spec in `right`.
            self.list_highs_mut(ses_idx)
                .upsert(right.clone(), left.clone(), "0", ListMode::Alpha);
            self.counters.highs += 1;
            if self.config.mesvar_enabled(MessageCategory::Highlights) {
                self.tintin_puts2(
                    &format!("#Ok. {{{right}}} is now highlighted {left}."),
                    ses_idx,
                );
            }
        } else {
            self.tintin_puts2(
                "Invalid Highlighting color or effect, valid types are red, blue, cyan, green,",
                ses_idx,
            );
            self.tintin_puts2(
                "yellow, magenta, white, grey, black, brown, charcoal, light red, light blue,",
                ses_idx,
            );
            self.tintin_puts2(
                "light cyan, light magenta, light green, b red, b blue, b cyan, b green,",
                ses_idx,
            );
            self.tintin_puts2(
                "b yellow, b magenta, b white, b grey, b black, b brown, b charcoal, b light",
                ses_idx,
            );
            self.tintin_puts2(
                "red, b light blue, b light cyan, b light magenta, b light green, or 1-32, 50-69",
                ses_idx,
            );
        }
    }

    fn cmd_unhighlight(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_highs_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Highlights) {
            if removed.is_empty() {
                self.tintin_puts2("#THAT HIGHLIGHT IS NOT DEFINED.", ses_idx);
            } else {
                for n in removed {
                    self.tintin_puts2(
                        &format!("Ok. {{{}}} is no longer {}.", n.left, n.right),
                        ses_idx,
                    );
                }
            }
        }
    }

    fn cmd_variable(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts2("#THESE VARIABLES HAVE BEEN SET:", ses_idx);
            let lines: Vec<String> = self
                .list_vars(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if right.is_empty() {
            let matches: Vec<String> = self
                .list_vars(ses_idx)
                .search_wild(&left)
                .into_iter()
                .map(TinList::format_node)
                .collect();
            if matches.is_empty() {
                if self.config.mesvar_enabled(MessageCategory::Variables) {
                    self.tintin_puts2("#THAT VARIABLE IS NOT DEFINED.", ses_idx);
                }
            } else {
                for l in matches {
                    self.tintin_puts2(&l, ses_idx);
                }
            }
        } else {
            self.list_vars_mut(ses_idx)
                .upsert(left.clone(), right.clone(), "0", ListMode::Alpha);
            self.counters.vars += 1;
            if self.config.mesvar_enabled(MessageCategory::Variables) {
                self.tintin_puts2(&format!("#Ok. ${left} is now set to {{{right}}}."), ses_idx);
            }
        }
    }

    fn cmd_unvariable(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, _) = self.get_braced_arg(arg, true);
        let removed = self.list_vars_mut(ses_idx).delete_wild(&left);
        if self.config.mesvar_enabled(MessageCategory::Variables) {
            if removed.is_empty() {
                self.tintin_puts2("#THAT VARIABLE IS NOT DEFINED.", ses_idx);
            } else {
                for n in removed {
                    self.tintin_puts2(
                        &format!("#Ok. ${} is no longer a variable.", n.left),
                        ses_idx,
                    );
                }
            }
        }
    }

    fn cmd_push(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() || right.is_empty() {
            self.tintin_puts2("#Push what, where?", ses_idx);
            return;
        }

        let vars = self.list_vars_mut(ses_idx);
        if let Some(node) = vars.search_exact_mut(&left) {
            if !node.right.is_empty() {
                node.right.push_str(", ");
            }
            node.right.push_str(&right);
        } else {
            vars.insert(left.clone(), right.clone(), "0", ListMode::Alpha);
            self.counters.vars += 1;
        }

        if self.config.mesvar_enabled(MessageCategory::Variables) {
            self.tintin_puts2(&format!("#Ok. ${left} is now set to {{{right}}}."), ses_idx);
        }
    }

    fn cmd_remove(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        if left.is_empty() || right.is_empty() {
            self.tintin_puts2("#Remove what, where?", ses_idx);
            return;
        }

        let vars = self.list_vars_mut(ses_idx);
        if let Some(node) = vars.search_exact_mut(&left) {
            node.right = remove_list_element(&node.right, &right);
        } else {
            self.tintin_puts2("#Bad list name in #remove.", ses_idx);
        }
    }

    fn cmd_select(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (raw_left, rest) = self.get_braced_arg(arg, false);
        let elapsed = self.elapsed_secs();
        let left = self.expand_session_vars(&raw_left, ses_idx, elapsed);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() || right.is_empty() {
            self.tintin_puts2("#Select what, where?", ses_idx);
            return;
        }

        let mut parts = left.splitn(3, ',');
        let list_name = parts.next().unwrap_or("").trim();
        let mode = parts.next().unwrap_or("").trim();
        let place = parts.next().unwrap_or("").trim();

        let Some(list_val) = self
            .list_vars(ses_idx)
            .search_exact(list_name)
            .map(|n| n.right.clone())
        else {
            self.tintin_puts2("#Unknown list in #select.", ses_idx);
            return;
        };

        match select_list_element(&list_val, mode, place) {
            Ok(Some(selected)) => {
                self.action_vars.vars[0] = selected;
                let cmd = substitute_vars(&right, &self.action_vars);
                self.parse_input(&cmd, ses_idx);
            }
            Ok(None) => {}
            Err(()) => {
                self.tintin_puts2("#Bad syntax in #select.", ses_idx);
            }
        }
    }

    fn cmd_case(&mut self, arg: &str, ses_idx: Option<usize>, upper: bool) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        if left.is_empty() || right.is_empty() {
            let cmd = if upper { "#toupper" } else { "#tolower" };
            self.tintin_puts2(&format!("#Syntax: {cmd} <var> <text>"), ses_idx);
            return;
        }
        let transformed = if upper {
            right.to_uppercase()
        } else {
            right.to_lowercase()
        };
        self.list_vars_mut(ses_idx)
            .upsert(left.clone(), transformed.clone(), "0", ListMode::Alpha);
        self.counters.vars += 1;
        if self.config.mesvar_enabled(MessageCategory::Variables) {
            self.tintin_puts2(
                &format!("#Ok. ${left} is now set to {{{transformed}}}."),
                ses_idx,
            );
        }
    }

    fn cmd_capture(&mut self, arg: &str, ses_idx: Option<usize>) {
        let Some(idx) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts2("#No session active.", ses_idx);
            return;
        };
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        if left.is_empty() || right.is_empty() {
            self.tintin_puts2("#Syntax: #capture <var> <starttext>", ses_idx);
            return;
        }
        self.sessions[idx].myvars.delete_exact(&left);
        // Fixed bug from VARIABLE.c: deleted from `captures`, not `myvars` twice!
        self.sessions[idx]
            .captures
            .upsert(left, right, "0", ListMode::Alpha);
    }

    fn cmd_loop(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if !left.contains(',') {
            let Some(dollar_pos) = left.find('$') else {
                self.tintin_puts2("#Bad listname in #loop", ses_idx);
                return;
            };
            let after_dollar = &left[dollar_pos + 1..];
            let (pop_mode, name_slice) = match after_dollar.strip_prefix('@') {
                Some(s) => (true, s),
                None => (false, after_dollar),
            };
            let var_name: String = name_slice
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();

            let matched = self
                .list_vars(ses_idx)
                .search_wild(&var_name)
                .first()
                .map(|n| (n.left.clone(), n.right.clone()));

            let Some((exact_key, list_val)) = matched else {
                self.tintin_puts2("#Bad listname in #loop", ses_idx);
                return;
            };

            // WinTin loops list items from tail to head (`VARIABLE.c:695-733`).
            let mut items: Vec<String> = crate::variable::split_list_elements(&list_val);
            while let Some(item) = items.pop() {
                if pop_mode {
                    let remaining = items.join(", ");
                    if let Some(n) = self.list_vars_mut(ses_idx).search_exact_mut(&exact_key) {
                        n.right = remaining;
                    }
                }
                self.action_vars.vars[0] = item;
                let cmd = substitute_vars(&right, &self.action_vars);
                self.parse_input(&cmd, ses_idx);
            }
            return;
        }

        let elapsed = self.elapsed_secs();
        let expanded = self.expand_session_vars(&left, ses_idx, elapsed);
        let Some((a_str, b_str)) = expanded.split_once(',') else {
            self.tintin_puts2("#Wrong number of arguments in #loop", ses_idx);
            return;
        };
        let (Ok(start), Ok(end)) = (a_str.trim().parse::<i64>(), b_str.trim().parse::<i64>())
        else {
            self.tintin_puts2("#Wrong number of arguments in #loop", ses_idx);
            return;
        };

        let mut counter = start;
        let max_iters = 10_000usize;
        let mut iters = 0usize;
        loop {
            if iters >= max_iters {
                self.tintin_debug("#Loop safety iteration cap reached.", ses_idx);
                break;
            }
            iters += 1;
            self.action_vars.vars[0] = counter.to_string();
            let cmd = substitute_vars(&right, &self.action_vars);
            self.parse_input(&cmd, ses_idx);

            if start < end {
                counter += 1;
                if counter > end {
                    break;
                }
            } else if start > end {
                counter -= 1;
                if counter < end {
                    break;
                }
            } else {
                break;
            }
        }
    }

    fn cmd_match(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (outvar, rest) = self.get_braced_arg(arg, false);
        let (invar, rest) = self.get_braced_arg(rest, false);
        let (pattern, rest) = self.get_braced_arg(rest, false);
        let (format, _) = self.get_braced_arg(rest, true);

        if outvar.is_empty() || invar.is_empty() {
            self.tintin_puts2("#Syntax: #match <outvar> <invar> <match> <format>", ses_idx);
            return;
        }

        // Fixed bug from VARIABLE.c: delete from `tempvars` (common or session), never crash when ses is None!
        self.list_vars_mut(ses_idx).delete_exact(&outvar);

        let Some(in_val) = self
            .list_vars(ses_idx)
            .search_exact(&invar)
            .map(|n| n.right.clone())
        else {
            self.tintin_puts2("#Bad list name in #match.", ses_idx);
            return;
        };

        let elapsed = self.elapsed_secs();
        let expanded_pat = self.expand_session_vars(&pattern, ses_idx, elapsed);
        let mut results = Vec::new();
        for item in crate::variable::split_list_elements(&in_val) {
            if check_one_action_with_pattern(&item, &expanded_pat, &pattern, &mut self.action_vars)
            {
                let formatted = self.prepare_actionalias(&format, ses_idx);
                results.push(formatted);
            }
        }

        self.list_vars_mut(ses_idx)
            .upsert(outvar, results.join(", "), "0", ListMode::Alpha);
    }

    fn cmd_math(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        let expr = self.prepare_actionalias(&right, ses_idx);

        let val = match eval_expression(&expr) {
            Ok(v) => v,
            Err(EvalError::UnmatchedParentheses) => {
                self.tintin_puts2("#Unmatched parentheses error.", None);
                0
            }
            Err(EvalError::InvalidExpression(e)) => {
                self.tintin_puts2(&format!("#Invalid expression to evaluate in {{{e}}}"), None);
                0
            }
        };

        self.list_vars_mut(ses_idx)
            .upsert(left, val.to_string(), "0", ListMode::Alpha);
    }

    fn cmd_if(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, rest) = self.get_braced_arg(rest, true);

        let expr = self.prepare_actionalias(&left, ses_idx);
        let cond = match eval_expression(&expr) {
            Ok(v) => v != 0,
            Err(EvalError::UnmatchedParentheses) => {
                self.tintin_puts2("#Unmatched parentheses error.", None);
                false
            }
            Err(EvalError::InvalidExpression(e)) => {
                self.tintin_puts2(&format!("#Invalid expression to evaluate in {{{e}}}"), None);
                false
            }
        };

        if cond {
            let cmd = self.prepare_actionalias(&right, ses_idx);
            self.parse_input(&cmd, ses_idx);
        } else {
            let (else_kw, after_kw) = get_arg_stop_spaces(rest);
            if else_kw == "else" {
                let (else_body, _) = self.get_braced_arg(after_kw, true);
                let cmd = self.prepare_actionalias(&else_body, ses_idx);
                self.parse_input(&cmd, ses_idx);
            }
        }
    }

    fn cmd_rnd(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        if left.is_empty() || right.is_empty() {
            self.tintin_puts2("#Syntax: #rndnum <var> <(int)upperlimit>", ses_idx);
            return;
        }
        let upper: u64 = right.trim().parse::<i64>().unwrap_or(0).max(1) as u64;
        let val = (self.next_rand() % upper) + 1;
        let val_str = val.to_string();
        self.list_vars_mut(ses_idx)
            .upsert(left.clone(), val_str.clone(), "0", ListMode::Alpha);
        if self.config.mesvar_enabled(MessageCategory::Variables) {
            self.tintin_puts2(&format!("#Ok. ${left} is now set to {{{val_str}}}."), ses_idx);
        }
    }

    // -------------------------------------------------------------------------
    // Path commands (`PATH.c`)
    // -------------------------------------------------------------------------

    fn cmd_mark(&mut self, ses_idx: Option<usize>) {
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            self.sessions[i].path.clear();
            self.tintin_puts("#Beginning of path marked.", Some(i));
        } else {
            self.tintin_puts("#No session active => NO PATH!", ses_idx);
        }
    }

    fn cmd_map(&mut self, arg: &str, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts2("No session active => NO PATH!", ses_idx);
            return;
        };
        let (mut dir, _) = self.get_braced_arg(arg, true);
        for (full, abbr) in [
            ("west", "w"),
            ("east", "e"),
            ("north", "n"),
            ("south", "s"),
            ("up", "u"),
            ("down", "d"),
        ] {
            if dir.starts_with(full) {
                dir = abbr.to_string();
                break;
            }
        }
        self.check_insert_path(&dir, i);
    }

    fn check_insert_path(&mut self, command: &str, ses_idx: usize) {
        if !self.return_flag || ses_idx >= self.sessions.len() {
            return;
        }
        let dir_entry = self.sessions[ses_idx]
            .pathdirs
            .search_exact(command)
            .map(|n| (n.left.clone(), n.right.clone()));
        if let Some((fwd, rev)) = dir_entry {
            if self.sessions[ses_idx].path.len() >= MAX_PATH_LENGTH {
                self.sessions[ses_idx].path.pop_front();
            }
            self.sessions[ses_idx].path.push_back(fwd, rev, "0");
        }
    }

    fn cmd_path(&mut self, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("No session active => NO PATH!", ses_idx);
            return;
        };
        let dirs: Vec<String> = self.sessions[i]
            .path
            .iter()
            .map(|n| n.left.clone())
            .collect();
        let mut line = String::from("#Path:  ");
        let mut len = 0usize;
        for d in dirs {
            if len + d.len() > 70 {
                self.tintin_puts(&line, Some(i));
                line = String::from("#Path:  ");
                len = 0;
            }
            line.push_str(&d);
            line.push(' ');
            len += d.len() + 1;
        }
        self.tintin_puts(&line, Some(i));
    }

    fn cmd_savepath(&mut self, arg: &str, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts2("No session active => NO PATH TO SAVE!", ses_idx);
            return;
        };
        let (alias_name, _) = self.get_braced_arg(arg, true);
        if alias_name.is_empty() || self.sessions[i].path.is_empty() {
            self.tintin_puts("#Error: no alias for savepath or no path", Some(i));
            return;
        }
        let joined: String = self.sessions[i]
            .path
            .iter()
            .map(|n| n.left.as_str())
            .collect::<Vec<_>>()
            .join(";");
        let cmd = format!("{}alias {{{alias_name}}} {{{joined}}}", self.config.tintin_char);
        self.parse_input(&cmd, Some(i));
    }

    fn cmd_return(&mut self, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#No session active => NO PATH!", ses_idx);
            return;
        };
        let Some(step) = self.sessions[i].path.pop_back() else {
            self.tintin_puts("#No place to return from!", Some(i));
            return;
        };
        // Note: faithful to PATH.c, where `pathdir` right holds reverse direction!
        // Note: original PATH.c had a double-flip bug where `opposites[]` flipped `ln->right` AGAIN
        // if someone defined `#pathdir {n} {s}` (turning `s` back into `n`!).
        // We send `step.right` directly (or if `step.right == step.left`, invert cardinal direction).
        let reverse_cmd = if step.right == step.left {
            match step.right.as_str() {
                "n" => "s".to_string(),
                "s" => "n".to_string(),
                "e" => "w".to_string(),
                "w" => "e".to_string(),
                "u" => "d".to_string(),
                "d" => "u".to_string(),
                _ => step.right,
            }
        } else {
            step.right
        };
        self.return_flag = false;
        self.parse_input(&reverse_cmd, Some(i));
        self.return_flag = true;
    }

    fn cmd_unpath(&mut self, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#No session active => NO PATH!", ses_idx);
            return;
        };
        if self.sessions[i].path.pop_back().is_some() {
            self.tintin_puts("#Ok.  Forgot that move.", Some(i));
        } else {
            self.tintin_puts("#No move to forget!", Some(i));
        }
    }

    fn cmd_pathdir(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts2("#These PATHDIRS have been defined:", ses_idx);
            let lines: Vec<String> = self
                .list_pathdirs(ses_idx)
                .iter()
                .map(TinList::format_node)
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
        } else if right.is_empty() {
            let matches: Vec<String> = self
                .list_pathdirs(ses_idx)
                .search_wild(&left)
                .into_iter()
                .map(TinList::format_node)
                .collect();
            if matches.is_empty() {
                if self.config.mesvar_enabled(MessageCategory::Pathdirs) {
                    self.tintin_puts2("#That PATHDIR is not defined.", ses_idx);
                }
            } else {
                for l in matches {
                    self.tintin_puts2(&l, ses_idx);
                }
            }
        } else {
            self.list_pathdirs_mut(ses_idx)
                .upsert(left.clone(), right.clone(), "0", ListMode::Alpha);
            self.counters.pathdirs += 1;
            if self.config.mesvar_enabled(MessageCategory::Pathdirs) {
                self.tintin_puts2(
                    &format!("#Ok.  {{{left}}} is marked in #path. {{{right}}} is it's #return."),
                    ses_idx,
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // History, Ticks, Sessions
    // -------------------------------------------------------------------------

    fn cmd_history(&mut self, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#NO SESSION ACTIVE => NO HISTORY, DUMMY!", ses_idx);
            return;
        };
        let count = self.sessions[i].history.len().min(30);
        let lines: Vec<String> = (0..count)
            .rev()
            .map(|idx| format!("{idx:2} {} ", self.sessions[i].history[idx]))
            .collect();
        for l in lines {
            self.tintin_puts2(&l, Some(i));
        }
    }

    fn cmd_tick(&mut self, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#NO SESSION ACTIVE => NO TICKER!", ses_idx);
            return;
        };
        if self.sessions[i].tickstatus {
            let secs = self.sec_to_tick;
            self.tintin_puts(&format!("THERE'S NOW {secs} SECONDS TO NEXT TICK."), Some(i));
        } else {
            self.tintin_puts("MY TICKER IS OFF! DUNNO SECONDS TO TICK", Some(i));
        }
    }

    fn cmd_tickon(&mut self, ses_idx: Option<usize>) {
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            self.sessions[i].tickstatus = true;
            self.tintin_puts("#TICKER IS NOW ON.", Some(i));
        } else {
            self.tintin_puts("#NO SESSION ACTIVE => NO TICKER!", ses_idx);
        }
    }

    fn cmd_tickoff(&mut self, ses_idx: Option<usize>) {
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            self.sessions[i].tickstatus = false;
            self.tintin_puts("#TICKER IS NOW OFF.", Some(i));
        } else {
            self.tintin_puts("#NO SESSION ACTIVE => NO TICKER!", ses_idx);
        }
    }

    fn cmd_tickset(&mut self, arg: &str, ses_idx: Option<usize>) {
        if ses_idx.is_none() {
            self.tintin_puts("#NO SESSION ACTIVE => NO TICKER!", ses_idx);
            return;
        }
        let now = current_unix_secs();
        let trimmed = arg.trim();
        let tick_size = self.config.tick_size.max(1);
        if let Ok(window) = trimmed.parse::<u64>() {
            let secs_into = now.saturating_sub(self.tick_origin_secs) % tick_size;
            if secs_into < window || tick_size.saturating_sub(secs_into) < window {
                self.tick_origin_secs = now;
                self.sec_to_tick = tick_size;
            }
        } else {
            self.tick_origin_secs = now;
            self.sec_to_tick = tick_size;
        }
    }

    fn cmd_ticksize(&mut self, arg: &str, ses_idx: Option<usize>) {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            self.tintin_puts("#SET THE TICK-SIZE TO WHAT?", ses_idx);
            return;
        }
        match trimmed.parse::<u64>() {
            Ok(n) if n > 0 => {
                self.config.tick_size = n;
                self.tick_origin_secs = current_unix_secs();
                self.sec_to_tick = n;
                self.tintin_puts("#OK NEW TICKSIZE SET", ses_idx);
            }
            _ => {
                self.tintin_puts("#SPECIFY A NUMBER!!!!TRYING TO CRASH ME EH?", ses_idx);
            }
        }
    }

    fn cmd_session(&mut self, arg: &str, ses_idx: Option<usize>) -> Option<usize> {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if left.is_empty() {
            self.tintin_puts("#THESE SESSIONS HAVE BEEN DEFINED:", ses_idx);
            let lines: Vec<String> = (0..self.sessions.len())
                .map(|i| self.format_session_line(i))
                .collect();
            for l in lines {
                self.tintin_puts2(&l, ses_idx);
            }
            return ses_idx;
        }

        if right.is_empty() {
            if let Some(i) = self.find_session_index(&left) {
                let line = self.format_session_line(i);
                self.tintin_puts2(&line, ses_idx);
            } else {
                self.tintin_puts("#THAT SESSION IS NOT DEFINED.", ses_idx);
            }
            return ses_idx;
        }

        if right.starts_with("async") {
            self.tintin_puts(
                "#Legacy COM serial async sessions are not supported in WinTin26; use TCP host/port.",
                ses_idx,
            );
            return ses_idx;
        }

        let mut parts = right.split_whitespace();
        let Some(host) = parts.next() else {
            self.tintin_puts("#HEY! SPECIFY AN ADDRESS WILL YOU?", ses_idx);
            return ses_idx;
        };
        let Some(port_str) = parts.next() else {
            self.tintin_puts("#HEY! SPECIFY A PORT NUMBER WILL YOU?", ses_idx);
            return ses_idx;
        };
        let Ok(port) = port_str.parse::<u16>() else {
            self.tintin_puts("#THE PORT SHOULD BE A NUMBER.", ses_idx);
            return ses_idx;
        };

        match self.create_session(&left, host, port) {
            Ok(new_idx) => Some(new_idx),
            Err(err) => {
                self.tintin_puts(&err, ses_idx);
                ses_idx
            }
        }
    }

    fn format_session_line(&self, idx: usize) -> String {
        let s = &self.sessions[idx];
        let mut line = format!("{:<10}{}", s.name, s.address);
        if self.active_session == Some(idx) {
            line.push_str(" (active)");
        }
        if s.snoopstatus {
            line.push_str(" (snooped)");
        }
        if s.logfile.is_some() {
            line.push_str(" (logging)");
        }
        line
    }

    fn cmd_snoop(&mut self, arg: &str, ses_idx: Option<usize>) {
        let Some(cur_idx) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#NO SESSION ACTIVE => NO SNOOPING", ses_idx);
            return;
        };
        let (target_name, _) = self.get_braced_arg(arg, true);
        let target_idx = if target_name.is_empty() {
            cur_idx
        } else if let Some(i) = self.find_session_index(&target_name) {
            i
        } else {
            self.tintin_puts("#NO SESSION WITH THAT NAME!", ses_idx);
            return;
        };

        let new_state = !self.sessions[target_idx].snoopstatus;
        self.sessions[target_idx].snoopstatus = new_state;
        let name = self.sessions[target_idx].name.clone();
        if new_state {
            self.tintin_puts(&format!("#SNOOPING SESSION '{name}'"), ses_idx);
        } else {
            self.tintin_puts(&format!("#UNSNOOPING SESSION '{name}'"), ses_idx);
        }
    }

    fn cmd_zap(&mut self, ses_idx: Option<usize>) -> Option<usize> {
        self.tintin_puts("#ZZZZZZZAAAAAAAAPPPP!!!!!!!!! LET'S GET OUTTA HERE!!!!!!!!", ses_idx);
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            let name = self.sessions[i].name.clone();
            self.handle_session_closed(&name, None);
            self.active_session
        } else {
            self.cmd_end("end", None);
            None
        }
    }

    // -------------------------------------------------------------------------
    // Files, Logging, Textin, Tab Completion
    // -------------------------------------------------------------------------

    fn cmd_log(&mut self, arg: &str, ses_idx: Option<usize>) {
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts("#THERE'S NO SESSION TO LOG.", ses_idx);
            return;
        };
        if self.sessions[i].logfile.is_some() {
            self.sessions[i].logfile = None;
            self.sessions[i].logfile_path = None;
            self.tintin_puts("#OK. LOGGING TURNED OFF.", Some(i));
            return;
        }
        let (path, _) = self.get_braced_arg(arg, true);
        if path.is_empty() {
            self.tintin_puts("#SPECIFY A FILENAME.", Some(i));
            return;
        }
        match fs::File::create(&path) {
            Ok(f) => {
                self.sessions[i].logfile = Some(f);
                self.sessions[i].logfile_path = Some(path);
                self.tintin_puts("#OK. LOGGING.....", Some(i));
            }
            Err(_) => {
                self.tintin_puts("#COULDN'T OPEN FILE.", Some(i));
            }
        }
    }

    fn cmd_append(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        if ses_idx.is_none() {
            self.tintin_puts("#THERE'S NO SESSION.", ses_idx);
            return;
        }
        if left.is_empty() {
            self.tintin_puts("#SPECIFY A FILENAME.", ses_idx);
            return;
        }
        if right.is_empty() {
            self.tintin_puts("#NOTHING TO LOG.", ses_idx);
            return;
        }

        let formatted = self.prepare_actionalias(&right, ses_idx);
        match OpenOptions::new().create(true).append(true).open(&left) {
            Ok(mut f) => {
                let _ = writeln!(f, "{formatted}");
            }
            Err(_) => {
                self.tintin_puts("#COULDN'T OPEN FILE.", ses_idx);
            }
        }
    }

    pub fn cmd_read(&mut self, arg: &str, mut ses_idx: Option<usize>) -> Option<usize> {
        let (filename, _) = self.get_braced_arg(arg, true);
        let Ok(content) = fs::read_to_string(&filename) else {
            self.tintin_puts("#ERROR - COULDN'T OPEN THAT FILE.", ses_idx);
            return ses_idx;
        };

        let prev_puts = self.puts_echoing;
        if !self.config.verbose {
            self.puts_echoing = false;
        }
        self.counters = LoadCounters::default();

        let mut first = true;
        for raw_line in content.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            if first {
                self.puts_echoing = true;
                if let Some(ch) = line.chars().next() {
                    if ch.is_ascii_punctuation() {
                        self.cmd_char(&ch.to_string());
                    }
                }
                if !self.config.verbose {
                    self.puts_echoing = false;
                }
                first = false;
            }
            ses_idx = self.parse_input(line, ses_idx);
        }

        self.puts_echoing = prev_puts;
        if !self.config.verbose {
            self.print_load_summary(ses_idx);
        }
        ses_idx
    }

    pub fn cmd_readsrc(&mut self, arg: &str, mut ses_idx: Option<usize>) -> Option<usize> {
        let (filename, _) = self.get_braced_arg(arg, true);
        let Ok(content) = fs::read_to_string(&filename) else {
            self.tintin_puts("#ERROR - COULDN'T OPEN THAT FILE.", ses_idx);
            return ses_idx;
        };

        let prev_puts = self.puts_echoing;
        if !self.config.verbose {
            self.puts_echoing = false;
        }
        self.counters = LoadCounters::default();

        match parse_src_file_commands(&content) {
            Ok((first_ch, cmds)) => {
                if let Some(ch) = first_ch {
                    if ch.is_ascii_punctuation() {
                        self.puts_echoing = true;
                        self.cmd_char(&ch.to_string());
                        if !self.config.verbose {
                            self.puts_echoing = false;
                        }
                    }
                }
                for cmd in cmds {
                    ses_idx = self.parse_input(&cmd, ses_idx);
                }
                self.puts_echoing = prev_puts;
                if !self.config.verbose {
                    self.print_load_summary(ses_idx);
                }
            }
            Err((line_no, start_line)) => {
                self.puts_echoing = true;
                self.print_load_summary(ses_idx);
                self.tintin_puts2(
                    &format!("Buffer overflow on line {line_no} of the command file."),
                    ses_idx,
                );
                self.tintin_puts2(
                    &format!(
                        "Check for a Brackets error possibly in your Wintin command starting at line {start_line} of your command file."
                    ),
                    ses_idx,
                );
            }
        }
        ses_idx
    }

    fn print_load_summary(&mut self, ses_idx: Option<usize>) {
        let c = self.counters.clone();
        self.tintin_puts2(&format!("#OK. {} ALIASES LOADED.", c.aliases), ses_idx);
        self.tintin_puts2(&format!("#OK. {} ACTIONS LOADED.", c.actions), ses_idx);
        self.tintin_puts2(&format!("#OK. {} ANTISUBS LOADED.", c.antisubs), ses_idx);
        self.tintin_puts2(&format!("#OK. {} SUBSTITUTES LOADED.", c.subs), ses_idx);
        self.tintin_puts2(&format!("#OK. {} VARIABLES LOADED.", c.vars), ses_idx);
        self.tintin_puts2(&format!("#OK. {} HIGHLIGHTS LOADED.", c.highs), ses_idx);
    }

    fn cmd_write(&mut self, arg: &str, ses_idx: Option<usize>, session_only: bool) {
        let (filename, _) = self.get_braced_arg(arg, true);
        if filename.is_empty() {
            self.tintin_puts("#ERROR - COULDN'T OPEN THAT FILE.", ses_idx);
            return;
        }

        let content = match ses_idx {
            Some(i) if i < self.sessions.len() => {
                let s = &self.sessions[i];
                format_command_file(
                    self.config.tintin_char,
                    &s.aliases,
                    &s.actions,
                    &s.antisubs,
                    &s.subs,
                    &s.myvars,
                    &s.highs,
                    &s.pathdirs,
                    if session_only {
                        Some(&self.common)
                    } else {
                        None
                    },
                )
            }
            _ => format_command_file(
                self.config.tintin_char,
                &self.common.aliases,
                &self.common.actions,
                &self.common.antisubs,
                &self.common.subs,
                &self.common.myvars,
                &self.common.highs,
                &self.common.pathdirs,
                None,
            ),
        };

        if fs::write(&filename, content).is_ok() {
            if session_only {
                self.tintin_puts("#COMMANDO-FILE WRITTEN.", ses_idx);
            } else {
                self.tintin_puts("#COMMAND-FILE WRITTEN.", ses_idx);
            }
        } else {
            self.tintin_puts("#ERROR - COULDN'T OPEN THAT FILE.", ses_idx);
        }
    }

    fn cmd_textin(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (filename, _) = self.get_braced_arg(arg, true);
        let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) else {
            self.tintin_puts(
                "You can't read any text in without a session being active.",
                None,
            );
            return;
        };
        let Ok(content) = fs::read_to_string(&filename) else {
            self.tintin_puts("ERROR: No file exists under that name.", ses_idx);
            return;
        };
        for line in content.lines() {
            self.write_line_mud(line.trim_end_matches('\r'), i);
        }
        self.tintin_puts("File read - Success.", ses_idx);
    }

    fn cmd_tablist(&mut self) {
        if self.tab_words.is_empty() {
            self.tintin_puts2(
                "Sorry.. But you have no words in your tab completion file",
                None,
            );
            return;
        }
        let words = self.tab_words.clone();
        for chunk in words.chunks(3) {
            let line: String = chunk.iter().map(|w| format!("{w:>25}")).collect();
            self.tintin_puts2(&line, None);
        }
    }

    fn cmd_tabread(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (filename, _) = self.get_braced_arg(arg, true);
        match read_tab_file(Path::new(&filename)) {
            Ok(words) => {
                self.tab_words = words;
                self.tintin_puts(&format!("tab completion file '{filename}' loaded."), None);
            }
            Err(_) => {
                self.tintin_puts(&format!("#ERROR - Couldn't open file '{filename}'."), ses_idx);
            }
        }
    }

    fn cmd_tabwrite(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (filename, _) = self.get_braced_arg(arg, true);
        if self.tab_words.is_empty() {
            self.tintin_puts2(
                "Sorry.. But you have no words in your tab completion file",
                None,
            );
            return;
        }
        if write_tab_file(Path::new(&filename), &self.tab_words).is_err() {
            self.tintin_puts(&format!("#ERROR - Couldn't open file '{filename}'."), ses_idx);
        }
    }

    fn cmd_tabadd(&mut self, arg: &str) {
        let (word, _) = self.get_braced_arg(arg, true);
        if word.is_empty() {
            self.tintin_puts("Sorry, you must have some word to add.", None);
            return;
        }
        self.tab_words.push(word.clone());
        self.tintin_puts(
            &format!("#New word {word} added to tab completion list."),
            None,
        );
    }

    fn cmd_tabdelete(&mut self, arg: &str) {
        let (word, _) = self.get_braced_arg(arg, true);
        if word.is_empty() {
            self.tintin_puts("#Sorry, you must have some word to delete.", None);
            return;
        }
        if self.tab_words.is_empty() {
            self.tintin_puts("#There are no words for you to delete!", None);
            return;
        }
        if let Some(pos) = self.tab_words.iter().position(|w| w == &word) {
            self.tab_words.remove(pos);
            self.tintin_puts("#Tab word deleted.", None);
        } else {
            self.tintin_puts("Word not found in list.", None);
        }
    }

    // -------------------------------------------------------------------------
    // Misc Commands (`MISC.C`)
    // -------------------------------------------------------------------------

    pub fn cmd_version(&mut self) {
        self.tintin_puts2(&format!("#You are using WinTin26 {VERSION_NUM}"), None);
        self.tintin_puts2(
            "#Original WinTin 95 by William Lees (http://wintin.org/) / TinTin++ v1.64",
            None,
        );
    }

    fn cmd_verbatim(&mut self) {
        self.config.verbatim = !self.config.verbatim;
        if self.config.verbatim {
            self.tintin_puts2("#All text is now sent 'as is'.", None);
        } else {
            self.tintin_puts2("#Text is no longer sent 'as is'.", None);
        }
    }

    fn cmd_redraw(&mut self) {
        self.config.redraw = !self.config.redraw;
        if self.config.redraw {
            self.tintin_puts2("#Ok. I now redraw input line when text arrives.", None);
        } else {
            self.tintin_puts2("#Ok. I no longer redraw the input line.", None);
        }
    }

    fn cmd_boss(&mut self) {
        for i in 0..50 {
            self.tintin_puts2(
                &format!(
                    "in-order traverse of tree starting from node {i} resulted in {} red nodes",
                    50 - i
                ),
                None,
            );
        }
    }

    fn cmd_bpp(&mut self) {
        self.config.bpp_mode = !self.config.bpp_mode;
        if self.config.bpp_mode {
            self.tintin_puts2("BPP mode on.", None);
        } else {
            self.tintin_puts2("BPP mode off.", None);
        }
    }

    fn cmd_char(&mut self, arg: &str) {
        let (val, _) = self.get_braced_arg(arg, true);
        if let Some(ch) = val.chars().next() {
            if ch.is_ascii_punctuation() {
                self.config.tintin_char = ch;
                self.tintin_puts2(&format!("#OK. TINTIN-CHAR is now {{{ch}}}"), None);
                return;
            }
        }
        self.tintin_puts2(
            "#SPECIFY A PROPER TINTIN-CHAR! SOMETHING LIKE # OR /!",
            None,
        );
    }

    fn cmd_echo(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (val, _) = self.get_braced_arg(arg, true);
        if val == "on" {
            self.config.echo = true;
        } else if val == "off" {
            self.config.echo = false;
        } else {
            self.config.echo = !self.config.echo;
        }
        if self.config.echo {
            self.tintin_puts("#ECHO IS NOW ON.", ses_idx);
        } else {
            self.tintin_puts("#ECHO IS NOW OFF.", ses_idx);
        }
    }

    fn cmd_end(&mut self, command: &str, ses_idx: Option<usize>) {
        if command != "end" {
            self.tintin_puts("#YOU HAVE TO WRITE #end - NO LESS, TO END!", ses_idx);
            return;
        }
        let names: Vec<String> = self.sessions.iter().map(|s| s.name.clone()).collect();
        for name in names {
            self.handle_session_closed(&name, None);
        }
        self.tintin_puts2(
            "TINTIN suffers from bloodlack, and the lack of a beating heart...",
            None,
        );
        self.tintin_puts2("TINTIN is dead! R.I.P.", None);
        self.tintin_puts2(
            "Your blood freezes as you hear TINTIN's death cry.",
            None,
        );
        self.events.push(EngineEvent::QuitRequested);
    }

    fn cmd_ignore(&mut self, ses_idx: Option<usize>) {
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            self.sessions[i].ignore = !self.sessions[i].ignore;
            if self.sessions[i].ignore {
                self.tintin_puts("#ACTIONS ARE IGNORED FROM NOW ON.", Some(i));
            } else {
                self.tintin_puts("#ACTIONS ARE NO LONGER IGNORED.", Some(i));
            }
        } else {
            self.tintin_puts("#No session active => Nothing to ignore!", ses_idx);
        }
    }

    fn cmd_presub(&mut self, ses_idx: Option<usize>) {
        self.config.presub = !self.config.presub;
        if self.config.presub {
            self.tintin_puts("#ACTIONS ARE NOW PROCESSED ON SUBSTITUTED BUFFER.", ses_idx);
        } else {
            self.tintin_puts("#ACTIONS ARE NO LONGER DONE ON SUBSTITUTED BUFFER.", ses_idx);
        }
    }

    fn cmd_togglesubs(&mut self, ses_idx: Option<usize>) {
        self.config.togglesubs = !self.config.togglesubs;
        if self.config.togglesubs {
            self.tintin_puts("#SUBSTITUTES ARE NOW IGNORED.", ses_idx);
        } else {
            self.tintin_puts("#SUBSTITUTES ARE NO LONGER IGNORED.", ses_idx);
        }
    }

    fn cmd_showme(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (body, _) = self.get_braced_arg(arg, true);
        let formatted = self.prepare_actionalias(&body, ses_idx);
        self.tintin_puts(&formatted, ses_idx);
    }

    fn cmd_debug(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (body, _) = self.get_braced_arg(arg, true);
        let formatted = self.prepare_actionalias(&body, ses_idx);
        self.tintin_debug(&formatted, ses_idx);
    }

    fn cmd_panel(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        let left_trim = left.trim();

        // `#panel {clear}` clears this session's sticky panel ring buffer.
        if left_trim.eq_ignore_ascii_case("clear") && right.trim().is_empty() {
            if let Some(i) = ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.clear_panel_log();
                }
            }
            return;
        }

        // `#panel {log} {<text>}` or `#panel {push} {<text>}` appends directly to the sticky panel ring buffer.
        if (left_trim.eq_ignore_ascii_case("log") || left_trim.eq_ignore_ascii_case("push"))
            && !right.trim().is_empty()
        {
            let formatted = self.prepare_actionalias(&right, ses_idx);
            if let Some(i) = ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.push_panel_log(&formatted);
                }
            }
            return;
        }

        // `#panel {1|2} {<text>}` updates legacy status bar panel 1/2 AND pushes non-empty text
        // to the session's sticky panel ring buffer.
        let ind: i32 = left_trim.parse().unwrap_or(0);
        if (1..=2).contains(&ind) {
            let formatted = self.prepare_actionalias(&right, ses_idx);
            if let Some(i) = ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.push_panel_log(&formatted);
                }
            }
            if ses_idx == self.active_session || ses_idx.is_none() {
                let slot = (ind - 1) as usize;
                self.panels[slot] = formatted.clone();
                self.events.push(EngineEvent::PanelText {
                    index: slot,
                    text: formatted,
                });
            }
            return;
        }

        // 1-arg shorthand `#panel {<text>}` appends directly to the sticky panel ring buffer
        // (e.g. `#action {%0 tells the group '%1'} {#panel {%0: %1}}`).
        if !left_trim.is_empty() && right.trim().is_empty() {
            let formatted = self.prepare_actionalias(&left, ses_idx);
            if let Some(i) = ses_idx {
                if let Some(ses) = self.sessions.get_mut(i) {
                    ses.push_panel_log(&formatted);
                }
            }
            return;
        }

        self.tintin_puts(
            "#PANEL USAGE: #panel {<text>} | #panel {log} {<text>} | #panel {clear} | #panel {<1|2>} {<text>}",
            ses_idx,
        );
    }

    fn cmd_update(&mut self, ses_idx: Option<usize>) {
        self.config.update_common = !self.config.update_common;
        if self.config.update_common {
            self.tintin_puts("#COMMON LISTS WILL BE UPDATED WHEN SESSION ENDS", ses_idx);
        } else {
            self.tintin_puts("#COMMON LISTS WILL NOT BE UPDATED", ses_idx);
        }
    }

    fn cmd_message(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (val, _) = self.get_braced_arg(arg, true);
        let categories = [
            "aliases",
            "actions",
            "substitutes",
            "antisubstitutes",
            "highlights",
            "variables",
            "pathdirs",
        ];
        if let Some((idx, name)) = categories
            .iter()
            .enumerate()
            .find(|(_, c)| is_abrev(&val, c))
        {
            self.config.mesvar[idx] = !self.config.mesvar[idx];
            let state = if self.config.mesvar[idx] { "ON." } else { "OFF." };
            self.tintin_puts2(
                &format!("#Ok. messages concerning {name} are now {state}"),
                ses_idx,
            );
        } else {
            self.tintin_puts2("#Invalid message type to toggle.", ses_idx);
        }
    }

    fn cmd_speedwalk(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (val, _) = self.get_braced_arg(arg, true);
        if !val.is_empty() {
            if val.eq_ignore_ascii_case("off") {
                self.config.speedwalk = false;
            } else if val.eq_ignore_ascii_case("on") {
                self.config.speedwalk = true;
            } else {
                self.tintin_puts("format: #SPEEDWALK <on/off>", ses_idx);
                return;
            }
        } else {
            self.config.speedwalk = !self.config.speedwalk;
        }
        if self.config.speedwalk {
            self.tintin_puts("#SPEEDWALK IS NOW ON.", ses_idx);
        } else {
            self.tintin_puts("#SPEEDWALK IS NOW OFF.", ses_idx);
        }
    }

    fn cmd_sound(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (val, _) = self.get_braced_arg(arg, true);
        if val.is_empty() {
            self.tintin_puts2("#What sound?", ses_idx);
        } else {
            self.events.push(EngineEvent::PlaySound(val));
        }
    }

    fn cmd_music(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (val, _) = self.get_braced_arg(arg, true);
        if val.is_empty() {
            self.tintin_puts2("#What music?", ses_idx);
        } else {
            self.events.push(EngineEvent::PlayMusic(val));
        }
    }

    fn cmd_split(&mut self) {
        self.splitting = true;
        self.show_in_window("\r\n> ", WIN_INPUT);
        self.events.push(EngineEvent::SplitModeChanged(true));
    }

    fn cmd_unsplit(&mut self) {
        self.splitting = false;
        self.events.push(EngineEvent::SplitModeChanged(false));
    }

    fn cmd_openwin(&mut self, arg: &str) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);
        let Ok(win_id) = left.trim().parse::<usize>() else {
            return;
        };
        if win_id > 9 {
            return;
        }
        if !right.is_empty() {
            self.windows[win_id].title = right;
        }
        self.show_in_window("", win_id);
    }

    fn cmd_killall(&mut self, ses_idx: Option<usize>) {
        if let Some(i) = ses_idx.filter(|&i| i < self.sessions.len()) {
            self.sessions[i].clear_lists();
            self.tintin_puts("Lists cleared.", Some(i));
        } else {
            self.common.clear();
            self.tintin_puts("Common lists cleared.", None);
        }
    }

    fn cmd_info(&mut self, ses_idx: Option<usize>) {
        let actions = self.list_actions(ses_idx).len();
        let aliases = self.list_aliases(ses_idx).len();
        let subs = self.list_subs(ses_idx).len();
        let antisubs = self.list_antisubs(ses_idx).len();
        let vars = self.list_vars(ses_idx).len();
        let highs = self.list_highs(ses_idx).len();
        let ignore = ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| usize::from(s.ignore))
            .unwrap_or(0);

        self.tintin_puts2("You have defined the following:", ses_idx);
        self.tintin_puts2(&format!("Actions : {actions}"), ses_idx);
        self.tintin_puts2(&format!("Aliases : {aliases}"), ses_idx);
        self.tintin_puts2(&format!("Substitutes : {subs}"), ses_idx);
        self.tintin_puts2(&format!("Antisubstitutes : {antisubs}"), ses_idx);
        self.tintin_puts2(&format!("Variables : {vars}"), ses_idx);
        self.tintin_puts2(&format!("Highlights : {highs}"), ses_idx);
        self.tintin_puts2(
            &format!(
                "Echo : {} (1 - on, 0 - off)    Speedwalking : {}   Redraw: {}",
                usize::from(self.config.echo),
                usize::from(self.config.speedwalk),
                usize::from(self.config.redraw),
            ),
            ses_idx,
        );
        self.tintin_puts2(
            &format!(
                "Toggle Subs: {}   Ignore Actions : {}   PreSub-ing: {}",
                usize::from(self.config.togglesubs),
                ignore,
                usize::from(self.config.presub),
            ),
            ses_idx,
        );
        self.tintin_puts2(
            &format!("Updating : {}", usize::from(self.config.update_common)),
            ses_idx,
        );
    }

    fn cmd_wizlist(&mut self, ses_idx: Option<usize>) {
        self.tintin_puts2(
            "==========================================================================",
            ses_idx,
        );
        self.tintin_puts2(
            "  There are too many people to thank for making tintin++ into one of the",
            ses_idx,
        );
        self.tintin_puts2(
            "finest clients available.  Those deserving mention though would be ",
            ses_idx,
        );
        self.tintin_puts2(
            "Peter Unold, Bill Reiss, Joann Ellsworth, Jeremy Jack, William Lees, and",
            ses_idx,
        );
        self.tintin_puts2(
            "the many people who send us bug reports and suggestions.",
            ses_idx,
        );
        self.tintin_puts2("            Enjoy!!!  And keep those suggestions coming in!!", ses_idx);
        self.tintin_puts2("                       The Management...", ses_idx);
        self.tintin_puts2(
            "==========================================================================",
            ses_idx,
        );
    }

    fn cmd_help(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (topic, _) = self.get_braced_arg(arg, true);
        for line in lookup_help(&topic) {
            self.tintin_puts2(&line, ses_idx);
        }
    }

    fn cmd_winmap(&mut self, arg: &str, ses_idx: Option<usize>) {
        let (left, rest) = self.get_braced_arg(arg, false);
        let (right, _) = self.get_braced_arg(rest, true);

        match left.as_str() {
            "start" => self.mapper.start(),
            "stop" => self.mapper.stop(),
            "mark" => self.mapper.mark(),
            "prompt" => self.mapper.flush_prompt(),
            "block" => self.mapper.block(),
            "clear" => self.mapper.clear(),
            "send" => {
                let formatted = self.prepare_actionalias(&right, ses_idx);
                self.mapper.send(&formatted);
            }
            "profile" => {
                let formatted = self.prepare_actionalias(&right, ses_idx);
                self.mapper.set_profile(&formatted);
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------------------
    // List accessors
    // -------------------------------------------------------------------------

    pub fn list_aliases(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.aliases)
            .unwrap_or(&self.common.aliases)
    }

    pub fn list_aliases_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].aliases
            }
            _ => &mut self.common.aliases,
        }
    }

    pub fn list_actions(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.actions)
            .unwrap_or(&self.common.actions)
    }

    pub fn list_actions_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].actions
            }
            _ => &mut self.common.actions,
        }
    }

    pub fn list_subs(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.subs)
            .unwrap_or(&self.common.subs)
    }

    pub fn list_subs_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].subs
            }
            _ => &mut self.common.subs,
        }
    }

    pub fn list_antisubs(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.antisubs)
            .unwrap_or(&self.common.antisubs)
    }

    pub fn list_antisubs_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].antisubs
            }
            _ => &mut self.common.antisubs,
        }
    }

    pub fn list_highs(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.highs)
            .unwrap_or(&self.common.highs)
    }

    pub fn list_highs_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].highs
            }
            _ => &mut self.common.highs,
        }
    }

    pub fn list_vars(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.myvars)
            .unwrap_or(&self.common.myvars)
    }

    pub fn list_vars_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].myvars
            }
            _ => &mut self.common.myvars,
        }
    }

    pub fn list_pathdirs(&self, ses_idx: Option<usize>) -> &TinList {
        ses_idx
            .and_then(|i| self.sessions.get(i))
            .map(|s| &s.pathdirs)
            .unwrap_or(&self.common.pathdirs)
    }

    pub fn list_pathdirs_mut(&mut self, ses_idx: Option<usize>) -> &mut TinList {
        match ses_idx {
            Some(i) if i < self.sessions.len() => {
                self.sessions[i].script_version = self.sessions[i].script_version.wrapping_add(1);
                &mut self.sessions[i].pathdirs
            }
            _ => &mut self.common.pathdirs,
        }
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Find the byte index right after the last ASCII space that is NOT inside an ANSI sequence.
fn find_word_wrap_split(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut last_space_after: Option<usize> = None;

    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b';') {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'm' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b' ' {
            last_space_after = Some(i + 1);
        }
        let ch = line[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }

    // Only split if there is non-empty text before the space (avoid infinite wrap on leading space).
    last_space_after.filter(|&pos| pos < line.len())
}

fn has_trailing_partial_ansi(s: &str) -> bool {
    if let Some(esc_pos) = s.rfind('\x1b') {
        let tail = &s[esc_pos + 1..];
        if tail.is_empty() {
            return true;
        }
        if let Some(params) = tail.strip_prefix('[') {
            return params
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b';' || b == b'?');
        }
    }
    false
}

/// Heuristic to detect an unterminated MUD prompt line (e.g. `287H 131V ... Exits:NEU> `,
/// `Password: `, `[More?] `) so subsequent server output drops cleanly to a fresh line.
fn looks_like_prompt(plain: &str) -> bool {
    let trimmed = plain.trim_end();
    matches!(
        trimmed.as_bytes().last(),
        Some(b'>' | b':' | b'?' | b']' | b'$' | b'#')
    )
}
