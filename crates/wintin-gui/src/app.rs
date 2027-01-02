//! Main `WinTinApp` shell:
//! - Single slim top bar with vector `[| ]` sidebar toggle (`Ctrl+B`)
//! - Collapsible left sidebar (`Profiles`, `Inspect`, `Session`, `Settings`)
//! - Recursive split-pane dock tree (`DockState`) with draggable, stackable tabs
//!   and a 5-way drop compass (`Center`, `Left`, `Right`, `Top`, `Bottom`)
//! - Detachable native OS windows (`WinTin26 - <title> (<host>:<port>)`)
//! - Per-session UIA / AccessKit nodes (`Command input`, `Send`, `Session status`, `Terminal output`)

use crate::dock::{
    draw_tab_pill, handle_splitter, paint_five_way_compass, paint_tab_bar_chrome, DockNode,
    DockState, DropZone, SplitDir, TabId,
};
use crate::fonts::configure_fonts;
use crate::input_bar::{
    drain_accesskit_set_values, input_bar_height, show_input_bar, InputBarAction, InputBarState,
};
use crate::sidebar::{
    show_profiles_modal, show_sidebar, ProfileSelection, SidebarAction, SidebarState,
};
use crate::sound::SoundPlayer;
use crate::storage::{AppSettings, LaunchSpec};
use crate::terminal_view::{show_terminal_viewport, TerminalAction, TerminalViewState};
use crate::theme::{
    apply_style, button, compact_button, paint_resize_grip, panel_frame, sidebar_toggle_button,
    terminal_frame, ThemePalette,
};
use egui::{
    Color32, Context, CornerRadius, Id, Key, Margin, Modifiers, Pos2, Rect, RichText, Sense,
    Stroke, Ui, Vec2, ViewportBuilder, ViewportId,
};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wintin_core::files::format_session_diff_file;
use wintin_core::msp::{resolve_safe_sound_path, MspAction};
use wintin_core::search::{effective_seq, UiaOutputQuery, UIA_DEFAULT_TAIL_LINES};
use wintin_core::session::CommonLists;
use wintin_core::telnet::{net_channel, NetMessage, TcpTransport};
use wintin_core::{EngineEvent, ScreenBuffer, WinTinEngine, WIN_INPUT, WIN_MAIN};

#[derive(Debug, Clone)]
struct SessionScriptBinding {
    path: PathBuf,
    inherited_baseline: CommonLists,
    last_saved_diff: String,
    last_checked_version: u64,
}

#[derive(Debug, Clone)]
struct UiaSessionCache {
    buffer_version: u64,
    connected: bool,
    unread_lines: usize,
    password_mode: bool,
    tick_sec: Option<u64>,
    panel0: String,
    panel1: String,
    panel_log_seq: u64,
    aliases_len: usize,
    actions_len: usize,
    vars_len: usize,
    query: UiaOutputQuery,
    cached_query: Option<UiaOutputQuery>,
    session_name: String,
    status_label: String,
    output_label: String,
    tail_lines_label: String,
    panel_output_label: String,
    status_author_id: String,
    output_author_id: String,
    tail_lines_author_id: String,
    panel_output_author_id: String,
    query_val: String,
    status_val: String,
    transcript: String,
    panel_transcript: String,
}

impl Default for UiaSessionCache {
    fn default() -> Self {
        let q = UiaOutputQuery::default();
        let query_val = q.display_value();
        Self {
            buffer_version: 0,
            connected: false,
            unread_lines: 0,
            password_mode: false,
            tick_sec: None,
            panel0: String::new(),
            panel1: String::new(),
            panel_log_seq: 0,
            aliases_len: 0,
            actions_len: 0,
            vars_len: 0,
            query: q,
            cached_query: None,
            session_name: String::new(),
            status_label: String::new(),
            output_label: String::new(),
            tail_lines_label: String::new(),
            panel_output_label: String::new(),
            status_author_id: String::new(),
            output_author_id: String::new(),
            tail_lines_author_id: String::new(),
            panel_output_author_id: String::new(),
            query_val,
            status_val: String::new(),
            transcript: String::new(),
            panel_transcript: String::new(),
        }
    }
}

/// Top-level WinTin26 GUI application.
pub struct WinTinApp {
    pub engine: WinTinEngine,
    pub settings: AppSettings,
    pub palette: ThemePalette,
    pub sound: SoundPlayer,

    pub dock: DockState,
    pub sidebar: SidebarState,
    pub terminal_states: Vec<TerminalViewState>,
    pub session_terminal_states: HashMap<u64, TerminalViewState>,
    pub session_input_states: HashMap<u64, InputBarState>,
    pub session_titles: HashMap<u64, String>,
    session_scripts: HashMap<u64, SessionScriptBinding>,
    session_uia_cache: HashMap<u64, UiaSessionCache>,
    pub detached_sessions: BTreeSet<u64>,
    pub detached_positions: HashMap<u64, Pos2>,
    pub detached_sizes: HashMap<u64, Vec2>,
    pub session_surface_sizes: HashMap<u64, Vec2>,
    pub last_active_surface_size: Option<Vec2>,
    pub detached_outer_rects: HashMap<u64, Rect>,
    /// `(ses_id, global_cursor_anchor, is_over_main_window)` while dragging a popped-out OS window.
    pub detached_drag: Option<(u64, Pos2, bool)>,
    pub detached_drop_target: Option<(u64, DropZone)>,
    pub main_inner_rect: Option<Rect>,
    pub input_state: InputBarState,

    pub persist_settings: bool,
    pub headless_mode: bool,
    pub quit_requested: bool,

    last_visible_rows: usize,
    last_style_key: Option<(ThemePalette, u32, u32)>,
    last_main_window_title: String,
    fonts_initialized: bool,

    transports: HashMap<String, TcpTransport>,
    net_tx: Sender<NetMessage>,
    net_rx: Receiver<NetMessage>,
    egui_ctx: Option<Context>,
    detached_vp_ids: Arc<Mutex<HashMap<String, ViewportId>>>,
    last_dock_sync_key: (Vec<(u64, bool)>, u16),
}

impl WinTinApp {
    /// Construct a production `WinTinApp` inside `eframe::run_native`.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        startup_rc: Option<String>,
        read_profile: bool,
    ) -> Self {
        let settings = if read_profile {
            AppSettings::load()
        } else {
            AppSettings::default()
        };
        configure_fonts(&cc.egui_ctx, &settings.font_family);

        let mut app = Self::build_core(settings, true, Some(cc.egui_ctx.clone()));
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .ok();
        app.engine
            .initialize(startup_rc.as_deref(), home.as_deref());
        app.process_engine_events();
        app.sync_dock_tabs();
        app
    }

    /// Construct a deterministic headless `WinTinApp` for `egui_kittest` tests.
    pub fn new_headless() -> Self {
        let settings = AppSettings::default();
        let mut app = Self::build_core(settings, false, None);
        app.sound = SoundPlayer::headless();
        app.headless_mode = true;
        app.engine.cmd_version();
        app.process_engine_events();
        app
    }

    fn build_core(
        settings: AppSettings,
        persist_settings: bool,
        egui_ctx: Option<Context>,
    ) -> Self {
        let palette = settings.effective_palette();
        let mut engine = WinTinEngine::new();
        apply_settings_to_engine(&settings, &mut engine);

        let (net_tx, net_rx) = net_channel();
        let num_wins = engine.windows.len();
        let mut sidebar = SidebarState::default();
        if !settings.profiles.is_empty() {
            sidebar.profile_sel = ProfileSelection::Mud(0);
        }

        Self {
            engine,
            settings,
            palette,
            sound: SoundPlayer::default(),
            dock: DockState::default(),
            sidebar,
            terminal_states: vec![TerminalViewState::default(); num_wins],
            session_terminal_states: HashMap::new(),
            session_input_states: HashMap::new(),
            session_titles: HashMap::new(),
            session_scripts: HashMap::new(),
            session_uia_cache: HashMap::new(),
            detached_sessions: BTreeSet::new(),
            detached_positions: HashMap::new(),
            detached_sizes: HashMap::new(),
            session_surface_sizes: HashMap::new(),
            last_active_surface_size: None,
            detached_outer_rects: HashMap::new(),
            detached_drag: None,
            detached_drop_target: None,
            main_inner_rect: None,
            input_state: InputBarState::default(),
            persist_settings,
            headless_mode: false,
            quit_requested: false,
            last_visible_rows: 30,
            last_style_key: None,
            last_main_window_title: "WinTin26".to_string(),
            fonts_initialized: false,
            transports: HashMap::new(),
            net_tx,
            net_rx,
            egui_ctx,
            detached_vp_ids: Arc::new(Mutex::new(HashMap::new())),
            last_dock_sync_key: (Vec::new(), 0),
        }
    }

    fn sync_visuals(&mut self, ctx: &Context) {
        if !self.fonts_initialized {
            configure_fonts(ctx, &self.settings.font_family);
            self.fonts_initialized = true;
        }
        let key = (
            self.palette.clone(),
            self.settings.ui_scale.to_bits(),
            self.settings.font_size.to_bits(),
        );
        if self.last_style_key.as_ref() != Some(&key) {
            apply_style(
                ctx,
                &self.palette,
                self.settings.ui_scale,
                self.settings.font_size,
            );
            self.last_style_key = Some(key);
        }
    }

    /// Ensure dock tabs stay synchronized with live sessions and open child windows.
    pub fn sync_dock_tabs(&mut self) {
        let mut child_mask = 0u16;
        for w in self.engine.windows.iter().filter(|w| w.open && w.id >= 1 && w.id <= 9) {
            child_mask |= 1u16 << w.id;
        }
        let unchanged = self.last_dock_sync_key.1 == child_mask
            && self.last_dock_sync_key.0.len() == self.engine.sessions.len()
            && self
                .last_dock_sync_key
                .0
                .iter()
                .zip(self.engine.sessions.iter())
                .all(|(&(id, det), s)| id == s.id && det == self.detached_sessions.contains(&s.id));
        if unchanged {
            return;
        }

        let live_ids: BTreeSet<u64> = self.engine.sessions.iter().map(|s| s.id).collect();
        self.detached_sessions.retain(|id| live_ids.contains(id));
        self.session_terminal_states
            .retain(|id, _| live_ids.contains(id));
        self.session_input_states
            .retain(|id, _| live_ids.contains(id));
        self.session_titles.retain(|id, _| live_ids.contains(id));
        self.session_scripts.retain(|id, _| live_ids.contains(id));
        self.session_surface_sizes
            .retain(|id, _| live_ids.contains(id));
        self.detached_sizes.retain(|id, _| live_ids.contains(id));
        self.detached_positions.retain(|id, _| live_ids.contains(id));
        self.detached_outer_rects
            .retain(|id, _| live_ids.contains(id));
        self.session_uia_cache
            .retain(|id, _| live_ids.contains(id));
        if let Ok(mut vps) = self.detached_vp_ids.lock() {
            vps.clear();
            for s in &self.engine.sessions {
                if self.detached_sessions.contains(&s.id) {
                    vps.insert(s.name.clone(), detached_viewport_id(s.id));
                }
            }
        }
        self.last_dock_sync_key = (
            self.engine
                .sessions
                .iter()
                .map(|s| (s.id, self.detached_sessions.contains(&s.id)))
                .collect(),
            child_mask,
        );

        // Remove dock tabs for closed or detached sessions, and closed child windows.
        for tab in self.dock.all_tabs() {
            match tab {
                TabId::Session(id) => {
                    if !live_ids.contains(&id) || self.detached_sessions.contains(&id) {
                        self.dock.remove_tab(&tab);
                    }
                }
                TabId::ChildWindow(wid) => {
                    if wid >= self.engine.windows.len() || !self.engine.windows[wid].open {
                        self.dock.remove_tab(&tab);
                    }
                }
            }
        }

        // Add any newly created docked sessions (e.g. via `#ses`) to the dock.
        let docked_ids: Vec<u64> = self
            .engine
            .sessions
            .iter()
            .filter(|s| !self.detached_sessions.contains(&s.id))
            .map(|s| s.id)
            .collect();
        for id in docked_ids {
            if !self.dock.contains(&TabId::Session(id)) {
                self.dock.open_or_focus(TabId::Session(id));
            }
        }

        // Add any newly opened child windows (`1..=9`).
        let open_children: Vec<usize> = self
            .engine
            .windows
            .iter()
            .filter(|w| w.open && w.id >= 1 && w.id <= 9)
            .map(|w| w.id)
            .collect();
        for wid in open_children {
            if !self.dock.contains(&TabId::ChildWindow(wid)) {
                self.dock.add_background_tab(TabId::ChildWindow(wid));
            }
        }
    }

    /// Poll background TCP sockets (coalescing burst chunks per session) and advance the 1-second WinTin ticker.
    pub fn poll_background(&mut self) {
        let mut incoming: Vec<NetMessage> = Vec::new();
        while let Ok(msg) = self.net_rx.try_recv() {
            // Coalesce consecutive Data chunks for the same session so burst packets
            // (e.g. combat spam or `who` lists) are processed in one pass.
            if let NetMessage::Data {
                session_name,
                bytes,
            } = msg
            {
                if let Some(NetMessage::Data {
                    session_name: prev_name,
                    bytes: prev_bytes,
                }) = incoming.last_mut()
                {
                    if prev_name == &session_name {
                        prev_bytes.extend_from_slice(&bytes);
                        continue;
                    }
                }
                incoming.push(NetMessage::Data {
                    session_name,
                    bytes,
                });
            } else {
                incoming.push(msg);
            }
        }

        for msg in incoming {
            match msg {
                NetMessage::Connected { .. } => {}
                NetMessage::Data {
                    session_name,
                    bytes,
                } => {
                    self.engine.feed_mud_bytes(&session_name, &bytes);
                    self.process_engine_events();
                }
                NetMessage::Disconnected {
                    session_name,
                    reason,
                } => {
                    self.transports.remove(&session_name);
                    self.engine
                        .mark_session_disconnected(&session_name, Some(&reason));
                    self.process_engine_events();
                }
                NetMessage::Error {
                    session_name,
                    message,
                } => {
                    let target_ses = self.engine.find_session_index(&session_name);
                    self.engine
                        .tintin_puts(&format!("#Network error ({session_name}): {message}"), target_ses);
                }
            }
        }

        if !self.headless_mode {
            self.engine.tick_now();
            self.process_engine_events();
        }

        self.sync_dock_tabs();
    }

    /// Fulfill all side-effect events emitted by `WinTinEngine`.
    pub fn process_engine_events(&mut self) {
        let events = self.engine.drain_events();
        for ev in events {
            match ev {
                EngineEvent::ConnectTcp {
                    session_name,
                    host,
                    port,
                } => {
                    let detached_vps = self.detached_vp_ids.clone();
                    let wake_session = session_name.clone();
                    let wake: Option<Box<dyn Fn() + Send + 'static>> =
                        self.egui_ctx.clone().map(|ctx| {
                            Box::new(move || {
                                ctx.request_repaint();
                                if let Ok(vps) = detached_vps.lock() {
                                    if let Some(&vp) = vps.get(&wake_session) {
                                        ctx.request_repaint_of(vp);
                                    }
                                }
                            }) as Box<dyn Fn() + Send + 'static>
                        });
                    if let Some(mut old) = self.transports.remove(&session_name) {
                        old.close();
                    }
                    match TcpTransport::connect(
                        session_name.clone(),
                        &host,
                        port,
                        self.net_tx.clone(),
                        wake,
                    ) {
                        Ok(transport) => {
                            self.transports.insert(session_name.clone(), transport);
                        }
                        Err(err) => {
                            self.engine.mark_session_disconnected(
                                &session_name,
                                Some(&format!("Could not connect to {host}:{port}: {err}")),
                            );
                        }
                    }
                }
                EngineEvent::SendLine { session_name, line } => {
                    if let Some(transport) = self.transports.get_mut(&session_name) {
                        if let Err(err) = transport.send_line(&line) {
                            self.transports.remove(&session_name);
                            self.engine.mark_session_disconnected(
                                &session_name,
                                Some(&format!("Send failed: {err}")),
                            );
                        }
                    }
                }
                EngineEvent::SendRaw {
                    session_name,
                    bytes,
                } => {
                    if let Some(transport) = self.transports.get_mut(&session_name) {
                        let _ = transport.send_raw(&bytes);
                    }
                }
                EngineEvent::DisconnectSession { session_name } => {
                    if let Some(mut t) = self.transports.remove(&session_name) {
                        t.close();
                    }
                }
                EngineEvent::Bell => self.sound.play_bell(),
                EngineEvent::PlaySound(req) | EngineEvent::PlayMusic(req) => {
                    if let Some(safe) = resolve_safe_sound_path(&self.settings.msp_dir, &req) {
                        self.sound.play_wav_file(&safe);
                    }
                }
                EngineEvent::Msp(act) => match act {
                    MspAction::Play { path, .. } => self.sound.play_wav_file(&path),
                    MspAction::Stop { .. } => self.sound.stop_all(),
                    MspAction::MissingFile { requested, .. } => {
                        if self.settings.msp_echo {
                            self.engine
                                .tintin_debug(&format!("#MSP file not found: {requested}"), None);
                        }
                    }
                    MspAction::DebugEcho(_) => {}
                },
                EngineEvent::PanelText { .. } => {}
                EngineEvent::SplitModeChanged(_) => {}
                EngineEvent::WindowOpened { id, .. } => {
                    if id >= 1 && id <= 9 {
                        self.dock.add_background_tab(TabId::ChildWindow(id));
                    }
                }
                EngineEvent::QuitRequested => {
                    self.quit_requested = true;
                }
                EngineEvent::ShowSmartClient => {}
            }
        }
    }

    /// Launch a resolved `Global -> MUD -> Character` profile.
    pub fn launch_spec(&mut self, spec: LaunchSpec) {
        let unique_name = self.unique_session_name(&spec.session_name);
        let prev_active = self.engine.active_session;

        match self
            .engine
            .create_session(&unique_name, &spec.host, spec.port)
        {
            Ok(new_idx) => {
                let ses_id = self.engine.sessions[new_idx].id;
                if !spec.display_title.trim().is_empty() {
                    self.session_titles
                        .insert(ses_id, spec.display_title.clone());
                }
                self.engine.sessions[new_idx]
                    .buffer
                    .set_max_lines(self.settings.max_scrollback_lines);
                self.process_engine_events();

                // 1. Apply inherited Global -> MUD layers first.
                for script in &spec.inherited_scripts {
                    self.engine.submit_input_for_session(
                        Some(&unique_name),
                        &format!("#read {{{script}}}"),
                    );
                    self.process_engine_events();
                }
                for cmd in &spec.inherited_commands {
                    self.engine
                        .submit_input_for_session(Some(&unique_name), cmd);
                    self.process_engine_events();
                }

                // 2. Snapshot inherited Global + MUD baseline before applying the Character layer.
                let inherited_baseline = self
                    .engine
                    .find_session_by_id(ses_id)
                    .map(|idx| self.engine.sessions[idx].snapshot_lists())
                    .unwrap_or_default();

                // 3. Apply Character script file and any legacy inline commands.
                if let Some(ref char_script) = spec.character_script {
                    if char_script.is_file() {
                        let script_str = char_script.to_string_lossy();
                        self.engine.submit_input_for_session(
                            Some(&unique_name),
                            &format!("#read {{{script_str}}}"),
                        );
                        self.process_engine_events();
                    }
                }
                for cmd in &spec.character_commands {
                    self.engine
                        .submit_input_for_session(Some(&unique_name), cmd);
                    self.process_engine_events();
                }

                // 4. Bind character script for automatic saving on prompt script edits.
                if let Some(path) = spec.character_script {
                    let (last_saved_diff, last_checked_version) = self
                        .engine
                        .find_session_by_id(ses_id)
                        .map(|idx| {
                            let ses = &self.engine.sessions[idx];
                            let cur = ses.snapshot_lists();
                            (
                                format_session_diff_file(
                                    self.engine.config.tintin_char,
                                    &cur,
                                    &inherited_baseline,
                                ),
                                ses.script_version,
                            )
                        })
                        .unwrap_or_default();
                    self.session_scripts.insert(
                        ses_id,
                        SessionScriptBinding {
                            path,
                            inherited_baseline,
                            last_saved_diff,
                            last_checked_version,
                        },
                    );
                }

                if spec.detached_window {
                    if let Some(sz) = self.last_active_surface_size {
                        self.detached_sizes
                            .insert(ses_id, Vec2::new(sz.x.max(480.0), sz.y.max(320.0)));
                    }
                    self.detached_sessions.insert(ses_id);
                    self.session_input_states
                        .entry(ses_id)
                        .or_default()
                        .request_focus = true;
                    if let Some(prev) = prev_active.filter(|&i| i < self.engine.sessions.len()) {
                        self.engine.active_session = Some(prev);
                    }
                } else {
                    self.dock.open_or_focus(TabId::Session(ses_id));
                    self.session_input_states
                        .entry(ses_id)
                        .or_default()
                        .request_focus = true;
                }
            }
            Err(err) => {
                self.engine.tintin_puts(&err, None);
            }
        }
    }

    /// Detach a session by ID into its own independent OS window, preserving the
    /// exact MUD surface geometry of the active docked tab.
    pub fn detach_session(&mut self, ses_id: u64) {
        if let Some(sz) = self
            .session_surface_sizes
            .get(&ses_id)
            .copied()
            .or(self.last_active_surface_size)
        {
            self.detached_sizes
                .insert(ses_id, Vec2::new(sz.x.max(480.0), sz.y.max(320.0)));
        }
        self.detached_sessions.insert(ses_id);
        self.session_input_states
            .entry(ses_id)
            .or_default()
            .request_focus = true;
        self.dock.remove_tab(&TabId::Session(ses_id));
        if self.engine.active_session().is_some_and(|s| s.id == ses_id) {
            if let Some((idx, _)) = self
                .engine
                .sessions
                .iter()
                .enumerate()
                .find(|(_, s)| !self.detached_sessions.contains(&s.id))
            {
                self.engine.active_session = Some(idx);
            }
        }
    }

    /// Dock a detached session back into the main dock tree.
    pub fn dock_session(&mut self, ses_id: u64) {
        self.detached_sessions.remove(&ses_id);
        if let Some(idx) = self.engine.find_session_by_id(ses_id) {
            self.engine.active_session = Some(idx);
            self.dock.open_or_focus(TabId::Session(ses_id));
        }
    }

    /// Open the centered `Profiles` modal focused on `sel`.
    pub fn open_profiles_modal(&mut self, sel: ProfileSelection) {
        self.sidebar.profile_sel = sel;
        self.sidebar.show_profiles_modal = true;
    }

    /// Render the complete WinTin26 UI inside `ui` (shared by `eframe::App::ui`
    /// and `egui_kittest::Harness`).
    pub fn render_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.main_inner_rect = ctx.input(|i| i.viewport().inner_rect);
        self.sync_visuals(&ctx);
        self.poll_background();
        self.handle_global_shortcuts(&ctx);

        // 1. Optional Split Input Log strip when `#split` is active
        if self.engine.splitting {
            egui::Panel::bottom("wintin_split_input_log")
                .resizable(true)
                .default_size(80.0)
                .min_size(48.0)
                .max_size(200.0)
                .frame(terminal_frame(&self.palette, Margin::symmetric(10, 4), 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Split Input")
                                .small()
                                .strong()
                                .color(self.palette.muted_fg()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(compact_button("Unsplit")).clicked() {
                                self.engine.submit_input("#unsplit");
                                self.process_engine_events();
                            }
                        });
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("split_input_scroll")
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in self.engine.windows[WIN_INPUT].buffer.lines() {
                                if !line.plain.is_empty() {
                                    ui.label(
                                        RichText::new(&line.plain)
                                            .monospace()
                                            .color(self.palette.terminal_fg()),
                                    );
                                }
                            }
                        });
                });
        }

        // 2. Collapsible Left Profiles Sidebar (`Ctrl+B`): fixed user-controlled width
        let mut sidebar_divider_center: Option<Pos2> = None;
        if self.settings.show_sidebar {
            let panel_resp = egui::Panel::left("wintin_sidebar")
                .resizable(true)
                .default_size(240.0)
                .min_size(210.0)
                .max_size(380.0)
                .frame(panel_frame(&self.palette, Margin::same(10)))
                .show(ui, |ui| {
                    let actions = show_sidebar(
                        ui,
                        &mut self.settings,
                        &mut self.sidebar,
                        &self.palette,
                    );
                    self.handle_sidebar_actions(actions);
                });
            let r = panel_resp.response.rect;
            // Align with the exact center of the 1px right panel border stroke.
            sidebar_divider_center = Some(Pos2::new(r.max.x - 0.5, r.center().y.round()));
        }

        // 4. Central Panel: Recursive Split-Pane Dock Workspace OR Welcome View
        //    (The `[| ]` sidebar toggle lives inline in the top-left tab strip.)
        let cancel_drag = ctx.input(|i| i.key_pressed(Key::Escape))
            || (!self.headless_mode && is_escape_pressed_os())
            || self.sidebar.show_profiles_modal;
        if cancel_drag {
            self.dock.dragging_tab = None;
            self.detached_drag = None;
            self.detached_drop_target = None;
        }

        self.detached_drop_target = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                let detached_local_pos =
                    self.detached_drag
                        .and_then(|(ses_id, global_pos, over_main)| {
                            if !over_main {
                                return None;
                            }
                            let main_min = self.main_inner_rect?.min;
                            Some((
                                ses_id,
                                Pos2::new(global_pos.x - main_min.x, global_pos.y - main_min.y),
                            ))
                        });

                if self.dock.is_empty() {
                    self.show_welcome_workspace(ui);
                    if let Some((_ses_id, local_pos)) = detached_local_pos {
                        if area.contains(local_pos) {
                            ui.painter().rect_filled(
                                area.shrink(6.0),
                                CornerRadius::same(8),
                                self.palette.drop_preview_fill(),
                            );
                            ui.painter().rect_stroke(
                                area.shrink(6.0),
                                CornerRadius::same(8),
                                Stroke::new(1.5, self.palette.accent()),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                } else {
                    let mut dock_root = std::mem::replace(
                        &mut self.dock.root,
                        DockNode::Leaf {
                            id: 0,
                            tabs: Vec::new(),
                            active: 0,
                        },
                    );
                    let mut pending_drop: Option<(u64, TabId, u64, DropZone)> = None;
                    let mut pending_reorder: Option<(u64, TabId, u64, usize)> = None;
                    let mut pending_close: Option<TabId> = None;
                    let mut pending_detach: Option<u64> = None;
                    let mut pending_reconnect: Option<u64> = None;

                    self.render_dock_node(
                        ui,
                        &ctx,
                        &mut dock_root,
                        area,
                        area.min,
                        detached_local_pos,
                        &mut pending_drop,
                        &mut pending_reorder,
                        &mut pending_close,
                        &mut pending_detach,
                        &mut pending_reconnect,
                    );
                    self.dock.root = dock_root;

                    if let Some((src, tab, dst, idx)) = pending_reorder {
                        self.dock.move_tab_to_index(src, tab, dst, idx);
                        self.dock.dragging_tab = None;
                    } else if let Some((src, tab, dst, zone)) = pending_drop {
                        self.dock.drop_tab(src, tab, dst, zone);
                        self.dock.dragging_tab = None;
                    } else if !self.is_primary_button_held(&ctx) {
                        // Tear off a session tab into a detached OS window when dropped outside the main window.
                        if let Some((_src, tab)) = self.dock.dragging_tab.take() {
                            if let TabId::Session(ses_id) = tab {
                                let (outside, global_cursor) = self.is_cursor_outside_main(&ctx);
                                if outside {
                                    if let Some(gp) = global_cursor {
                                        self.detached_positions.insert(
                                            ses_id,
                                            Pos2::new(gp.x - 120.0, gp.y - 24.0),
                                        );
                                    } else if let (Some(main_rect), Some(p)) =
                                        (self.main_inner_rect, ui.input(|i| i.pointer.latest_pos()))
                                    {
                                        self.detached_positions.insert(
                                            ses_id,
                                            Pos2::new(
                                                main_rect.min.x + p.x - 120.0,
                                                main_rect.min.y + p.y - 24.0,
                                            ),
                                        );
                                    }
                                    pending_detach = Some(ses_id);
                                }
                            }
                        }
                    }

                    if let Some(ses_id) = pending_reconnect {
                        self.reconnect_session_by_id(ses_id);
                    } else if let Some(ses_id) = pending_detach {
                        self.detach_session(ses_id);
                    } else if let Some(tab) = pending_close {
                        self.close_tab(&tab);
                    }
                }
            });

        // Visual feedback while dragging a tab:
        // - Inside main window: subtle floating drag ghost pill.
        // - Outside main window (session tab): darken main window + highlight border to indicate pop-out.
        if let Some((_, ref drag_tab)) = self.dock.dragging_tab {
            ctx.request_repaint();
            let is_session = matches!(drag_tab, TabId::Session(_));
            let (outside, _) = self.is_cursor_outside_main(&ctx);
            if is_session && outside {
                let r = ctx.content_rect();
                let layer = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    Id::unique("wintin_tab_popout_overlay"),
                ));
                layer.rect_filled(r, 0.0, self.palette.backdrop_fill());
                layer.rect_stroke(
                    r.shrink(2.0),
                    CornerRadius::same(4),
                    Stroke::new(2.0, self.palette.highlight_border()),
                    egui::StrokeKind::Inside,
                );
            } else if let Some(pos) = self.live_main_cursor_pos(&ctx) {
                let (label, _, _) = self.tab_display_info(drag_tab);
                let layer = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("wintin_tab_drag_ghost"),
                ));
                let galley = layer.layout_no_wrap(
                    label,
                    egui::FontId::proportional(13.0),
                    self.palette.terminal_fg(),
                );
                let ghost_rect = Rect::from_min_size(
                    pos + Vec2::new(12.0, 12.0),
                    Vec2::new(galley.size().x + 20.0, 26.0),
                );
                layer.rect_filled(
                    ghost_rect,
                    CornerRadius::same(5),
                    self.palette.floating_overlay_bg(),
                );
                layer.rect_stroke(
                    ghost_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0, self.palette.muted_fg()),
                    egui::StrokeKind::Inside,
                );
                layer.galley(
                    Pos2::new(
                        ghost_rect.min.x + 10.0,
                        (ghost_rect.center().y - galley.size().y * 0.5).round(),
                    ),
                    galley,
                    self.palette.terminal_fg(),
                );
            }
        }

        // Paint subtle vertically centered resize grip on the sidebar divider
        // (`Order::Background` keeps it above the panels but strictly behind the
        // `Order::Middle` modal backdrop and `Order::Foreground` Profiles modal).
        if let Some(center) = sidebar_divider_center {
            let near_divider = !self.sidebar.show_profiles_modal
                && ctx.input(|i| {
                    i.pointer
                        .hover_pos()
                        .is_some_and(|p| (p.x - center.x).abs() <= 6.0)
                });
            let layer = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Background,
                Id::unique("wintin_sidebar_resize_grip"),
            ));
            paint_resize_grip(&layer, center, true, near_divider, &self.palette);
        }

        // 5. Centered Profiles Modal (`Ctrl+K`)
        let modal_actions =
            show_profiles_modal(&ctx, &mut self.settings, &mut self.sidebar, &self.palette);
        self.handle_sidebar_actions(modal_actions);

        // 6. Detached Multi-Window Sessions (independent OS windows for Cubit UIA / dual-boxing)
        self.render_detached_windows(&ctx);

        // 7. Keep the main OS window title synced to the active tab (`Mud > Character`, or `WinTin26` when empty)
        self.sync_main_window_title(&ctx);
    }

    fn sync_main_window_title(&mut self, ctx: &Context) {
        let desired = self
            .dock
            .focused_tab()
            .map(|tab| self.tab_display_info(&tab).0)
            .unwrap_or_else(|| "WinTin26".to_string());
        if self.last_main_window_title != desired {
            self.last_main_window_title = desired.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(desired));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dock_node(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        node: &mut DockNode,
        rect: Rect,
        workspace_origin: Pos2,
        detached_local_pos: Option<(u64, Pos2)>,
        pending_drop: &mut Option<(u64, TabId, u64, DropZone)>,
        pending_reorder: &mut Option<(u64, TabId, u64, usize)>,
        pending_close: &mut Option<TabId>,
        pending_detach: &mut Option<u64>,
        pending_reconnect: &mut Option<u64>,
    ) {
        match node {
            DockNode::Split {
                id,
                dir,
                ratio,
                first,
                second,
            } => {
                let split_thickness = 4.0f32;
                match dir {
                    SplitDir::Horizontal => {
                        let w = (rect.width() - split_thickness).max(20.0);
                        let left_w = (w * *ratio).round();
                        let r1 = Rect::from_min_max(
                            rect.min,
                            Pos2::new(rect.min.x + left_w, rect.max.y),
                        );
                        let handle_r = Rect::from_min_max(
                            Pos2::new(r1.max.x, rect.min.y),
                            Pos2::new(r1.max.x + split_thickness, rect.max.y),
                        );
                        let r2 = Rect::from_min_max(Pos2::new(handle_r.max.x, rect.min.y), rect.max);

                        self.render_dock_node(
                            ui,
                            ctx,
                            first,
                            r1,
                            workspace_origin,
                            detached_local_pos,
                            pending_drop,
                            pending_reorder,
                            pending_close,
                            pending_detach,
                            pending_reconnect,
                        );
                        handle_splitter(ui, *id, *dir, handle_r, ratio, w, &self.palette);
                        self.render_dock_node(
                            ui,
                            ctx,
                            second,
                            r2,
                            workspace_origin,
                            detached_local_pos,
                            pending_drop,
                            pending_reorder,
                            pending_close,
                            pending_detach,
                            pending_reconnect,
                        );
                    }
                    SplitDir::Vertical => {
                        let h = (rect.height() - split_thickness).max(20.0);
                        let top_h = (h * *ratio).round();
                        let r1 = Rect::from_min_max(
                            rect.min,
                            Pos2::new(rect.max.x, rect.min.y + top_h),
                        );
                        let handle_r = Rect::from_min_max(
                            Pos2::new(rect.min.x, r1.max.y),
                            Pos2::new(rect.max.x, r1.max.y + split_thickness),
                        );
                        let r2 = Rect::from_min_max(Pos2::new(rect.min.x, handle_r.max.y), rect.max);

                        self.render_dock_node(
                            ui,
                            ctx,
                            first,
                            r1,
                            workspace_origin,
                            detached_local_pos,
                            pending_drop,
                            pending_reorder,
                            pending_close,
                            pending_detach,
                            pending_reconnect,
                        );
                        handle_splitter(ui, *id, *dir, handle_r, ratio, h, &self.palette);
                        self.render_dock_node(
                            ui,
                            ctx,
                            second,
                            r2,
                            workspace_origin,
                            detached_local_pos,
                            pending_drop,
                            pending_reorder,
                            pending_close,
                            pending_detach,
                            pending_reconnect,
                        );
                    }
                }
            }
            DockNode::Leaf { id, tabs, active } => {
                let leaf_id = *id;
                if tabs.is_empty() {
                    return;
                }
                if *active >= tabs.len() {
                    *active = tabs.len() - 1;
                }

                let is_top_left_leaf = (rect.min.x - workspace_origin.x).abs() < 2.0
                    && (rect.min.y - workspace_origin.y).abs() < 2.0;

                let (header_rect, body_rect) = paint_tab_bar_chrome(ui, rect, &self.palette);
                let mut tab_rects: Vec<Rect> = Vec::with_capacity(tabs.len());

                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(header_rect.shrink2(Vec2::new(8.0, 5.0))),
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if is_top_left_leaf {
                                self.render_sidebar_toggle(ui);
                            }
                            for (t_idx, tab) in tabs.iter().enumerate() {
                                let is_active = t_idx == *active;
                                let is_dragging = self
                                    .dock
                                    .dragging_tab
                                    .as_ref()
                                    .is_some_and(|(_, dt)| dt == tab);
                                let (label, dot, unread) = self.tab_display_info(tab);
                                let pill = draw_tab_pill(
                                    ui,
                                    ("dock_tab", leaf_id, t_idx),
                                    &label,
                                    dot,
                                    unread,
                                    is_active,
                                    is_dragging,
                                    &self.palette,
                                );
                                tab_rects.push(pill.response.rect);
                                if pill.clicked {
                                    *active = t_idx;
                                    self.dock.focused_leaf = leaf_id;
                                    self.activate_tab_in_engine(tab);
                                }
                                if pill.drag_started {
                                    self.dock.dragging_tab = Some((leaf_id, tab.clone()));
                                }
                                if pill.close_clicked {
                                    *pending_close = Some(tab.clone());
                                }
                                if let TabId::Session(ses_id) = *tab {
                                    let is_connected = self
                                        .engine
                                        .find_session_by_id(ses_id)
                                        .is_some_and(|idx| self.engine.sessions[idx].connected);
                                    pill.response.context_menu(|ui| {
                                        if !is_connected && ui.button("Reconnect").clicked() {
                                            *pending_reconnect = Some(ses_id);
                                            ui.close();
                                        }
                                        if ui.button("Pop Out to Window").clicked() {
                                            *pending_detach = Some(ses_id);
                                            ui.close();
                                        }
                                        let close_label = if is_connected {
                                            "Disconnect"
                                        } else {
                                            "Close Tab"
                                        };
                                        if ui.button(close_label).clicked() {
                                            *pending_close = Some(tab.clone());
                                            ui.close();
                                        }
                                    });
                                }
                            }
                        });
                    },
                );

                // Pane body: always render the active tab so UIA nodes (`Command input`,
                // `Terminal output`, `Session status`, etc.) never transiently disappear
                // during resize or minimization frames. Only record non-collapsed sizes.
                let active_tab = tabs[*active].clone();
                if body_rect.height() > 16.0 && body_rect.width() > 16.0 {
                    let sz = body_rect.size();
                    if leaf_id == self.dock.focused_leaf || self.last_active_surface_size.is_none() {
                        self.last_active_surface_size = Some(sz);
                    }
                    if let TabId::Session(ses_id) = active_tab {
                        self.session_surface_sizes.insert(ses_id, sz);
                    }
                }
                let safe_body = Rect::from_min_max(
                    body_rect.min,
                    Pos2::new(
                        body_rect.max.x.max(body_rect.min.x + 1.0),
                        body_rect.max.y.max(body_rect.min.y + 1.0),
                    ),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(safe_body), |ui| {
                    ui.set_clip_rect(safe_body);
                    self.render_tab_body(ui, ctx, leaf_id, &active_tab);
                });

                // Tab-bar reorder indicator when dragging a tab over this pane's header,
                // 5-way Drag Compass overlay when dragging over the pane body, or
                // full-edge drop preview when dragging a popped-out OS window back over this pane.
                if let Some((src_leaf, drag_tab)) = self.dock.dragging_tab.clone() {
                    let (outside, _) = self.is_cursor_outside_main(ctx);
                    if !outside {
                        if let Some(pointer) = self.live_main_cursor_pos(ctx) {
                            if header_rect.contains(pointer) && !tab_rects.is_empty() {
                                let insert_idx = tab_rects
                                    .iter()
                                    .filter(|r| pointer.x > r.center().x)
                                    .count();
                                let bar_x = if insert_idx == 0 {
                                    tab_rects[0].min.x - 3.0
                                } else if insert_idx >= tab_rects.len() {
                                    tab_rects[tab_rects.len() - 1].max.x + 3.0
                                } else {
                                    (tab_rects[insert_idx - 1].max.x + tab_rects[insert_idx].min.x)
                                        * 0.5
                                };
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(bar_x.round(), header_rect.min.y + 5.0),
                                        Pos2::new(bar_x.round(), header_rect.max.y - 5.0),
                                    ],
                                    Stroke::new(2.0, self.palette.accent()),
                                );
                                if !self.is_primary_button_held(ctx) {
                                    *pending_reorder =
                                        Some((src_leaf, drag_tab, leaf_id, insert_idx));
                                }
                            } else if body_rect.contains(pointer) {
                                let hovered_zone = paint_five_way_compass(
                                    ui,
                                    body_rect,
                                    pointer,
                                    &self.palette,
                                    true,
                                );
                                if !self.is_primary_button_held(ctx) {
                                    if let Some(zone) = hovered_zone {
                                        *pending_drop = Some((src_leaf, drag_tab, leaf_id, zone));
                                    }
                                }
                            }
                        }
                    }
                } else if let Some((_ses_id, local_pos)) = detached_local_pos {
                    if body_rect.contains(local_pos) {
                        if let Some(zone) =
                            paint_five_way_compass(ui, body_rect, local_pos, &self.palette, false)
                        {
                            self.detached_drop_target = Some((leaf_id, zone));
                        }
                    }
                }
            }
        }
    }

    fn render_tab_body(&mut self, ui: &mut Ui, ctx: &Context, leaf_id: u64, tab: &TabId) {
        match tab {
            TabId::Session(ses_id) => {
                let salt = format!("pane_{leaf_id}_ses_{ses_id}");
                self.render_session_body(ui, ctx, *ses_id, &salt, false);
            }
            TabId::ChildWindow(win_id) => {
                let wid = (*win_id).min(self.engine.windows.len() - 1);
                self.engine.windows[wid].unread_lines = 0;
                let salt = format!("pane_{leaf_id}_win_{wid}");
                let (term_actions, visible_rows) = show_terminal_viewport(
                    ui,
                    &salt,
                    &self.engine.windows[wid].buffer,
                    &mut self.terminal_states[wid],
                    &self.palette,
                    self.settings.font_size,
                    self.settings.line_height_mult,
                    self.settings.raw_ansi_mode,
                    false,
                    false,
                );
                self.last_visible_rows = visible_rows;
                expose_console_uia_node(ui, &self.engine.windows[wid].buffer, &salt);
                self.handle_terminal_actions(ctx, None, wid, term_actions);
            }
        }
    }

    /// Shared DRY renderer for a live session's terminal viewport, UIA nodes, and command bar
    /// (used identically by docked split panes and detached OS windows).
    fn render_session_body(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        ses_id: u64,
        salt: &str,
        is_popout: bool,
    ) {
        let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
            return;
        };
        self.engine.sessions[ses_idx].unread_lines = 0;
        let ses_name = self.engine.sessions[ses_idx].name.clone();
        let rect = ui.max_rect();
        let input_h = input_bar_height(ui, self.settings.font_size);
        let term_rect = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.max.x, (rect.max.y - input_h).max(rect.min.y)),
        );
        let input_rect = Rect::from_min_max(Pos2::new(rect.min.x, term_rect.max.y), rect.max);

        // Process command input BEFORE painting the terminal viewport so local command
        // echo appears in the exact same frame (0-frame echo latency) and TCP packets
        // hit the wire immediately before GPU rendering completes.
        ui.scope_builder(egui::UiBuilder::new().max_rect(input_rect), |ui| {
            let mut input_state = self
                .session_input_states
                .remove(&ses_id)
                .unwrap_or_default();
            let is_primary_pane = is_popout || self.focused_session_id() == Some(ses_id);
            let input_actions = show_input_bar(
                ui,
                &self.engine,
                Some(ses_idx),
                salt,
                &mut input_state,
                &self.palette,
                self.settings.font_size,
                self.sidebar.show_profiles_modal,
                is_primary_pane,
                is_popout,
            );
            self.session_input_states.insert(ses_id, input_state);
            if !input_actions.is_empty() {
                self.handle_input_actions(Some(&ses_name), Some(ses_id), input_actions);
                ctx.request_repaint();
            }
        });

        let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
            return;
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(term_rect), |ui| {
            ui.set_clip_rect(term_rect);
            self.auto_fit_wrap_width(ui, ses_idx);
            let mut view_state = self
                .session_terminal_states
                .remove(&ses_id)
                .unwrap_or_default();
            let show_reconnect = is_popout && !self.engine.sessions[ses_idx].connected;
            let (term_actions, visible_rows) = show_terminal_viewport(
                ui,
                salt,
                &self.engine.sessions[ses_idx].buffer,
                &mut view_state,
                &self.palette,
                self.settings.font_size,
                self.settings.line_height_mult,
                self.settings.raw_ansi_mode,
                is_popout,
                show_reconnect,
            );
            self.session_terminal_states.insert(ses_id, view_state);
            self.last_visible_rows = visible_rows;
            let cache = self.session_uia_cache.entry(ses_id).or_default();
            expose_session_uia_nodes(ui, &self.engine, ses_idx, salt, cache);
            self.handle_terminal_actions(ctx, Some(ses_idx), WIN_MAIN, term_actions);
        });
    }

    fn tab_display_info(&self, tab: &TabId) -> (String, Option<Color32>, usize) {
        match tab {
            TabId::Session(id) => {
                if let Some(idx) = self.engine.find_session_by_id(*id) {
                    let ses = &self.engine.sessions[idx];
                    let title = self
                        .session_titles
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| ses.name.clone());
                    (title, Some(self.palette.success()), ses.unread_lines)
                } else {
                    ("Session".to_string(), Some(self.palette.muted_fg()), 0)
                }
            }
            TabId::ChildWindow(wid) => {
                let w = &self.engine.windows[*wid];
                (format!("#{wid} {}", w.title), Some(self.palette.muted_fg()), w.unread_lines)
            }
        }
    }

    fn activate_tab_in_engine(&mut self, tab: &TabId) {
        if let TabId::Session(id) = tab {
            if let Some(idx) = self.engine.find_session_by_id(*id) {
                let name = self.engine.sessions[idx].name.clone();
                if self.engine.active_session_name() != Some(name.as_str()) {
                    self.engine.activate_session(&name);
                    self.process_engine_events();
                }
            }
        }
    }

    fn close_tab(&mut self, tab: &TabId) {
        match tab {
            TabId::Session(id) => {
                self.auto_save_session_script(*id);
                self.session_scripts.remove(id);
                if let Some(idx) = self.engine.find_session_by_id(*id) {
                    let name = self.engine.sessions[idx].name.clone();
                    self.engine
                        .handle_session_closed(&name, Some("Closed by user"));
                    self.process_engine_events();
                }
                self.dock.remove_tab(tab);
            }
            TabId::ChildWindow(wid) => {
                if *wid < self.engine.windows.len() {
                    self.engine.windows[*wid].open = false;
                }
                self.dock.remove_tab(tab);
            }
        }
    }

    fn render_sidebar_toggle(&mut self, ui: &mut Ui) {
        if sidebar_toggle_button(ui, self.settings.show_sidebar, &self.palette)
            .on_hover_text("Toggle Sidebar (Ctrl+B)")
            .clicked()
        {
            self.settings.show_sidebar = !self.settings.show_sidebar;
            self.save_settings_if_enabled();
        }
    }

    fn show_welcome_workspace(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let (header_rect, below_header) = paint_tab_bar_chrome(ui, rect, &self.palette);
        let input_h = input_bar_height(ui, self.settings.font_size);
        let welcome_rect = Rect::from_min_max(
            below_header.min,
            Pos2::new(
                below_header.max.x,
                (below_header.max.y - input_h).max(below_header.min.y),
            ),
        );
        let input_rect = Rect::from_min_max(
            Pos2::new(below_header.min.x, welcome_rect.max.y),
            below_header.max,
        );

        ui.scope_builder(
            egui::UiBuilder::new().max_rect(header_rect.shrink2(Vec2::new(8.0, 5.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    self.render_sidebar_toggle(ui);
                });
            },
        );

        ui.painter()
            .rect_filled(welcome_rect, 0.0, self.palette.terminal_bg());

        let box_w = 460.0f32.min(welcome_rect.width() - 48.0).max(260.0);
        let box_h = 260.0f32;
        let top_y = (welcome_rect.min.y + (welcome_rect.height() - box_h) * 0.42)
            .max(welcome_rect.min.y + 24.0);
        let left_x = welcome_rect.center().x - box_w * 0.5;
        let content_rect = Rect::from_min_size(Pos2::new(left_x, top_y), Vec2::new(box_w, box_h));

        ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
            ui.heading("WinTin26");
            ui.add_space(4.0);
            ui.label(
                RichText::new("MUD client ported from WinTin 95 (wintin.org) and TinTin++.")
                    .color(self.palette.muted_fg()),
            );
            ui.add_space(16.0);

            if ui.add(button("Open Profiles")).clicked() {
                let sel = self.sidebar.profile_sel;
                self.open_profiles_modal(sel);
            }

            ui.add_space(18.0);
            egui::Grid::new("welcome_hints_grid")
                .num_columns(2)
                .spacing([20.0, 7.0])
                .show(ui, |ui| {
                    let rows = [
                        ("Ctrl+B", "Toggle profiles sidebar"),
                        ("Ctrl+K", "Open profiles modal"),
                        ("#ses name host port", "Connect from the input bar"),
                        ("Drag tab", "Stack, split, or tear off window"),
                        ("Numpad 8 2 4 6 + -", "Move N, S, W, E, down, up"),
                    ];
                    for (key, desc) in rows {
                        ui.label(RichText::new(key).color(self.palette.terminal_fg()));
                        ui.label(RichText::new(desc).color(self.palette.muted_fg()));
                        ui.end_row();
                    }
                });
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(input_rect), |ui| {
            let mut input_state = std::mem::take(&mut self.input_state);
            let input_actions = show_input_bar(
                ui,
                &self.engine,
                None,
                "welcome_window",
                &mut input_state,
                &self.palette,
                self.settings.font_size,
                self.sidebar.show_profiles_modal,
                true,
                false,
            );
            self.input_state = input_state;
            self.handle_input_actions(None, None, input_actions);
        });
    }

    fn handle_sidebar_actions(&mut self, actions: Vec<SidebarAction>) {
        for act in actions {
            match act {
                SidebarAction::Launch(spec) => self.launch_spec(spec),
                SidebarAction::OpenProfilesModal(sel) => self.open_profiles_modal(sel),
                SidebarAction::SettingsChanged => {
                    self.palette = self.settings.effective_palette();
                    apply_settings_to_engine(&self.settings, &mut self.engine);
                    self.save_settings_if_enabled();
                }
            }
        }
    }

    fn render_detached_windows(&mut self, ctx: &Context) {
        let detached_ids: Vec<u64> = self.detached_sessions.iter().copied().collect();
        for ses_id in detached_ids {
            let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
                continue;
            };
            let ses_name = self.engine.sessions[ses_idx].name.clone();
            let title = self
                .session_titles
                .get(&ses_id)
                .cloned()
                .unwrap_or_else(|| ses_name.clone());
            let vp_id = detached_viewport_id(ses_id);

            let inner_size = self
                .detached_sizes
                .get(&ses_id)
                .copied()
                .unwrap_or(Vec2::new(920.0, 640.0));
            let mut builder = ViewportBuilder::default()
                .with_title(title)
                .with_icon(crate::app_icon())
                .with_inner_size(inner_size)
                .with_min_inner_size(Vec2::new(480.0, 320.0));
            if let Some(pos) = self.detached_positions.get(&ses_id) {
                builder = builder.with_position(*pos);
            }

            let mut should_dock = false;
            let mut should_close = false;
            let main_rect = self.main_inner_rect;

            ctx.show_viewport_immediate(vp_id, builder, |ui, _class| {
                let vp_ctx = ui.ctx().clone();
                if vp_ctx.input(|i| i.viewport().close_requested()) {
                    should_close = true;
                }
                if let Some(idx) = self.engine.find_session_by_id(ses_id) {
                    self.engine.sessions[idx].unread_lines = 0;
                }
                if vp_ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                    self.session_terminal_states
                        .entry(ses_id)
                        .or_default()
                        .open_search();
                }
                let salt = format!("detached_ses_{ses_id}");
                let local_text_focused = vp_ctx.memory(|m| {
                    m.has_focus(Id::unique((salt.as_str(), "wintin_command_input")))
                        || m.has_focus(Id::unique((salt.as_str(), "search_input")))
                });
                if !local_text_focused
                    && vp_ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
                {
                    if let Some(idx) = self.engine.find_session_by_id(ses_id) {
                        let buf = &self.engine.sessions[idx].buffer;
                        self.session_terminal_states
                            .entry(ses_id)
                            .or_default()
                            .select_all(buf);
                    }
                }

                // Track dragging this popped-out OS window by its native titlebar back over
                // the main window using the live OS cursor position for effortless edge/center docking.
                let esc_cancel = vp_ctx.input(|i| i.key_pressed(Key::Escape))
                    || (!self.headless_mode && is_escape_pressed_os());
                if esc_cancel {
                    if self
                        .detached_drag
                        .is_some_and(|(drag_id, _, _)| drag_id == ses_id)
                    {
                        self.detached_drag = None;
                        self.detached_drop_target = None;
                        ctx.request_repaint();
                    }
                } else if let Some(outer) = vp_ctx.input(|i| i.viewport().outer_rect) {
                    let prev = self.detached_outer_rects.insert(ses_id, outer);
                    // Only treat position changes with unchanged size as a titlebar move
                    // (resizing from the top/left border must never trigger drag-to-dock).
                    let moved = prev.is_some_and(|p| {
                        (p.min - outer.min).length_sq() > 1.0
                            && (p.size() - outer.size()).length_sq() < 1.0
                    });
                    let lmb_down = is_primary_mouse_down();
                    let ppp = ctx.pixels_per_point().max(0.5);
                    let anchor = get_global_cursor_pos(ppp)
                        .unwrap_or_else(|| Pos2::new(outer.center().x, outer.min.y + 16.0));
                    let was_dragging = self
                        .detached_drag
                        .is_some_and(|(drag_id, _, _)| drag_id == ses_id);

                    if (moved || was_dragging) && lmb_down {
                        let over_main = main_rect.is_some_and(|mr| mr.contains(anchor));
                        self.detached_drag = Some((ses_id, anchor, over_main));
                        if !over_main {
                            self.detached_drop_target = None;
                        }
                        ctx.request_repaint();
                    } else if was_dragging && !lmb_down {
                        if let Some((_, _, over_main)) = self.detached_drag.take() {
                            if over_main {
                                should_dock = true;
                            } else {
                                self.detached_drop_target = None;
                            }
                        }
                        ctx.request_repaint();
                    }
                }

                let salt = format!("detached_ses_{ses_id}");
                let docking_now = self
                    .detached_drag
                    .is_some_and(|(drag_id, _, over_main)| drag_id == ses_id && over_main);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        self.render_session_body(ui, &vp_ctx, ses_id, &salt, true);
                        if docking_now {
                            let r = vp_ctx.content_rect();
                            let layer = vp_ctx.layer_painter(egui::LayerId::new(
                                egui::Order::Foreground,
                                Id::unique((&salt, "dock_ready_overlay")),
                            ));
                            layer.rect_filled(r, 0.0, self.palette.backdrop_fill());
                            layer.rect_stroke(
                                r.shrink(2.0),
                                CornerRadius::same(4),
                                Stroke::new(2.0, self.palette.highlight_border()),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
            });

            if should_close {
                if self
                    .detached_drag
                    .is_some_and(|(drag_id, _, _)| drag_id == ses_id)
                {
                    self.detached_drag = None;
                    self.detached_drop_target = None;
                }
                self.auto_save_session_script(ses_id);
                self.session_scripts.remove(&ses_id);
                self.detached_sessions.remove(&ses_id);
                self.detached_positions.remove(&ses_id);
                self.detached_sizes.remove(&ses_id);
                self.detached_outer_rects.remove(&ses_id);
                self.engine
                    .handle_session_closed(&ses_name, Some("Closed by user"));
                self.process_engine_events();
            } else if should_dock {
                self.detached_positions.remove(&ses_id);
                self.detached_sizes.remove(&ses_id);
                self.detached_outer_rects.remove(&ses_id);
                if let Some((leaf_id, zone)) = self.detached_drop_target.take() {
                    self.detached_sessions.remove(&ses_id);
                    if let Some(idx) = self.engine.find_session_by_id(ses_id) {
                        self.engine.active_session = Some(idx);
                    }
                    self.dock
                        .drop_external_tab(TabId::Session(ses_id), leaf_id, zone);
                } else {
                    self.dock_session(ses_id);
                }
            }
        }
    }

    /// Persist any character-level script changes (added, overridden, or removed
    /// aliases, actions, variables, highlights, substitutes, antisubstitutes, or
    /// pathdirs) to the character's `.tin` script file when they differ from the
    /// last saved snapshot.
    pub fn auto_save_session_script(&mut self, ses_id: u64) {
        let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
            return;
        };
        let Some(binding) = self.session_scripts.get_mut(&ses_id) else {
            return;
        };
        let cur_version = self.engine.sessions[ses_idx].script_version;
        if cur_version == binding.last_checked_version {
            return;
        }
        binding.last_checked_version = cur_version;
        let current = self.engine.sessions[ses_idx].snapshot_lists();
        let new_diff = format_session_diff_file(
            self.engine.config.tintin_char,
            &current,
            &binding.inherited_baseline,
        );
        if new_diff != binding.last_saved_diff {
            if let Some(parent) = binding.path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            if std::fs::write(&binding.path, &new_diff).is_ok() {
                binding.last_saved_diff = new_diff;
            }
        }
    }

    fn handle_input_actions(
        &mut self,
        target_session: Option<&str>,
        target_ses_id: Option<u64>,
        actions: Vec<InputBarAction>,
    ) {
        for act in actions {
            match act {
                InputBarAction::SubmitLines(lines) => {
                    for line in lines {
                        self.engine
                            .submit_input_for_session(target_session, &line);
                        self.process_engine_events();
                    }
                    if let Some(id) = target_ses_id {
                        self.auto_save_session_script(id);
                        self.session_terminal_states
                            .entry(id)
                            .or_default()
                            .jump_to_bottom();
                    }
                }
                InputBarAction::TriggerMacro(vk) => {
                    self.engine.trigger_key_macro_for_session(target_session, &vk);
                    self.process_engine_events();
                    if let Some(id) = target_ses_id {
                        self.auto_save_session_script(id);
                    }
                }
                InputBarAction::PageScrollUp => {
                    if let Some(id) = target_ses_id {
                        let total = self
                            .engine
                            .find_session_by_id(id)
                            .map(|i| self.engine.sessions[i].buffer.len())
                            .unwrap_or(0);
                        self.session_terminal_states
                            .entry(id)
                            .or_default()
                            .page_scroll(true, self.last_visible_rows, total);
                    }
                }
                InputBarAction::PageScrollDown => {
                    if let Some(id) = target_ses_id {
                        let total = self
                            .engine
                            .find_session_by_id(id)
                            .map(|i| self.engine.sessions[i].buffer.len())
                            .unwrap_or(0);
                        self.session_terminal_states
                            .entry(id)
                            .or_default()
                            .page_scroll(false, self.last_visible_rows, total);
                    }
                }
            }
        }
    }

    fn handle_terminal_actions(
        &mut self,
        ctx: &Context,
        ses_idx: Option<usize>,
        win_id: usize,
        actions: Vec<TerminalAction>,
    ) {
        for act in actions {
            match act {
                TerminalAction::CopyText(txt) => {
                    ctx.copy_text(txt);
                }
                TerminalAction::SaveSelectionToFile(txt) => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Text files", &["txt", "log"])
                        .set_file_name("selection.txt")
                        .save_file()
                    {
                        let _ = std::fs::write(&path, txt);
                    }
                }
                TerminalAction::ClearBuffer => {
                    if let Some(idx) = ses_idx.filter(|&i| i < self.engine.sessions.len()) {
                        self.engine.sessions[idx].buffer.clear();
                    } else {
                        self.engine.windows[win_id].buffer.clear();
                    }
                }
                TerminalAction::FocusInput => {
                    if let Some(idx) = ses_idx.filter(|&i| i < self.engine.sessions.len()) {
                        let id = self.engine.sessions[idx].id;
                        self.session_input_states
                            .entry(id)
                            .or_default()
                            .request_focus = true;
                    } else {
                        self.input_state.request_focus = true;
                    }
                }
                TerminalAction::OpenUrl(url) => {
                    ctx.copy_text(url);
                }
                TerminalAction::MatchMainWindowSize => {
                    if let Some(sz) = self
                        .last_active_surface_size
                        .or_else(|| self.main_inner_rect.map(|r| r.size()))
                    {
                        let target = Vec2::new(sz.x.max(480.0), sz.y.max(320.0));
                        if let Some(idx) = ses_idx.filter(|&i| i < self.engine.sessions.len()) {
                            let id = self.engine.sessions[idx].id;
                            self.detached_sizes.insert(id, target);
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                    }
                }
                TerminalAction::Reconnect => {
                    if let Some(idx) = ses_idx.filter(|&i| i < self.engine.sessions.len()) {
                        let id = self.engine.sessions[idx].id;
                        self.reconnect_session_by_id(id);
                    }
                }
            }
        }
    }

    fn reconnect_session_by_id(&mut self, ses_id: u64) {
        if let Some(idx) = self.engine.find_session_by_id(ses_id) {
            let name = self.engine.sessions[idx].name.clone();
            if self.engine.reconnect_session(&name) {
                self.process_engine_events();
            }
        }
    }

    fn auto_fit_wrap_width(&mut self, ui: &mut Ui, ses_idx: usize) {
        let mono = egui::FontId::monospace(self.settings.font_size);
        let cw = ui.fonts_mut(|f| f.glyph_width(&mono, 'W').max(7.0));
        let cols = (((ui.available_width() - 28.0) / cw).floor() as usize).clamp(40, 240);
        if let Some(ses) = self.engine.sessions.get_mut(ses_idx) {
            ses.telnet.terminal_cols = cols as u16;
        }
        if self.settings.auto_wrap_viewport
            && self.engine.active_session == Some(ses_idx)
            && self.engine.config.wrap_length != cols
        {
            self.engine.config.set_wrap_length(cols);
        }
    }

    fn focused_session_id(&self) -> Option<u64> {
        match self.dock.focused_tab() {
            Some(TabId::Session(id)) => Some(id),
            _ => self
                .engine
                .active_session()
                .filter(|s| !self.detached_sessions.contains(&s.id))
                .map(|s| s.id),
        }
    }

    fn unique_session_name(&self, preferred: &str) -> String {
        let base = preferred.trim();
        let base = if base.is_empty() { "ses" } else { base };
        if self.engine.find_session_index(base).is_none() {
            return base.to_string();
        }
        for n in 2..=9999 {
            let candidate = format!("{base}{n}");
            if self.engine.find_session_index(&candidate).is_none() {
                return candidate;
            }
        }
        format!("{base}_new")
    }

    fn handle_global_shortcuts(&mut self, ctx: &Context) {
        let mut toggle_sidebar = false;
        let mut open_profiles = false;
        let mut open_search = false;
        let mut select_all = false;
        let mut zoom_delta: f32 = 0.0;
        let mut zoom_reset = false;

        let any_text_focused = ctx.egui_wants_keyboard_input();

        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::B) {
                toggle_sidebar = true;
            }
            if i.consume_key(Modifiers::COMMAND, Key::K) {
                open_profiles = true;
            }
            if i.consume_key(Modifiers::COMMAND, Key::F) {
                open_search = true;
            }
            if i.consume_key(Modifiers::COMMAND, Key::Plus)
                || i.consume_key(Modifiers::COMMAND, Key::Equals)
            {
                zoom_delta = 1.0;
            }
            if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                zoom_delta = -1.0;
            }
            if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                zoom_reset = true;
            }
            if !any_text_focused && i.consume_key(Modifiers::COMMAND, Key::A) {
                select_all = true;
            }
        });

        if toggle_sidebar {
            self.settings.show_sidebar = !self.settings.show_sidebar;
            self.save_settings_if_enabled();
        }
        if open_profiles {
            if self.sidebar.show_profiles_modal {
                self.sidebar.show_profiles_modal = false;
            } else {
                let sel = self.sidebar.profile_sel;
                self.open_profiles_modal(sel);
            }
        }
        if open_search {
            if let Some(id) = self.focused_session_id() {
                self.session_terminal_states
                    .entry(id)
                    .or_default()
                    .open_search();
            }
        }
        if select_all {
            if let Some(id) = self.focused_session_id() {
                if let Some(idx) = self.engine.find_session_by_id(id) {
                    let buf = &self.engine.sessions[idx].buffer;
                    self.session_terminal_states
                        .entry(id)
                        .or_default()
                        .select_all(buf);
                }
            }
        }
        if zoom_delta != 0.0 {
            self.settings.font_size = (self.settings.font_size + zoom_delta).clamp(11.0, 26.0);
            self.save_settings_if_enabled();
        } else if zoom_reset {
            self.settings.font_size = 15.0;
            self.save_settings_if_enabled();
        }
    }

    /// Check whether the primary mouse button is currently held (using OS ground truth
    /// on live Windows so mouse-up outside the client area is never missed).
    fn is_primary_button_held(&self, ctx: &Context) -> bool {
        if !self.headless_mode && cfg!(windows) {
            is_primary_mouse_down()
        } else {
            ctx.input(|i| i.pointer.primary_down())
        }
    }

    /// Return the pointer position in main-window logical coordinates (using live OS
    /// cursor coordinates when available so drag-out-then-back-in never stalls).
    fn live_main_cursor_pos(&self, ctx: &Context) -> Option<Pos2> {
        if !self.headless_mode {
            if let (Some(main_rect), Some(gp)) = (
                self.main_inner_rect,
                get_global_cursor_pos(ctx.pixels_per_point()),
            ) {
                return Some(Pos2::new(gp.x - main_rect.min.x, gp.y - main_rect.min.y));
            }
        }
        ctx.input(|i| i.pointer.hover_pos())
    }

    /// Check whether the pointer is currently outside the main OS window (using live
    /// OS cursor coordinates when available, with an egui fallback for headless tests).
    fn is_cursor_outside_main(&self, ctx: &Context) -> (bool, Option<Pos2>) {
        if !self.headless_mode {
            if let (Some(main_rect), Some(gp)) = (
                self.main_inner_rect,
                get_global_cursor_pos(ctx.pixels_per_point()),
            ) {
                return (!main_rect.shrink(4.0).contains(gp), Some(gp));
            }
        }
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let latest = ctx.input(|i| i.pointer.latest_pos());
        let outside =
            hover.is_none() || latest.is_none_or(|p| !ctx.content_rect().shrink(4.0).contains(p));
        (outside, None)
    }

    fn save_settings_if_enabled(&self) {
        if self.persist_settings {
            self.settings.save();
        }
    }
}

impl eframe::App for WinTinApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.render_ui(ui);

        if self.quit_requested {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    fn on_exit(&mut self) {
        self.sound.stop_all();
        self.save_settings_if_enabled();
        for (_, mut t) in self.transports.drain() {
            t.close();
        }
    }
}

/// Expose structured read-only Windows UIA / AccessKit nodes for a live MUD session
/// so AI agents (such as Cubit) can read game state and recent plain-text output directly.
/// Results are cached per-session by `(buffer.version(), status_fields)` for zero steady-state allocation.
fn expose_session_uia_nodes(
    ui: &mut Ui,
    engine: &WinTinEngine,
    ses_idx: usize,
    salt: &str,
    cache: &mut UiaSessionCache,
) {
    let Some(ses) = engine.sessions.get(ses_idx) else {
        return;
    };
    let zero_rect = Rect::from_min_size(ui.max_rect().min, Vec2::ZERO);
    let status_id = Id::unique((salt, "uia_session_status"));
    let output_id = Id::unique((salt, "uia_terminal_output"));
    let tail_lines_id = Id::unique((salt, "uia_tail_lines"));
    let panel_output_id = Id::unique((salt, "uia_panel_output"));

    // Keep all hidden UIA telemetry nodes zero-footprint so they never shadow
    // mouse hover, drag-selection, overflow tooltips, or context menus on terminal rows.
    let _ = ui.interact(zero_rect, status_id, Sense::hover());
    let _ = ui.interact(zero_rect, output_id, Sense::hover());
    let _ = ui.interact(zero_rect, tail_lines_id, Sense::hover());
    let _ = ui.interact(zero_rect, panel_output_id, Sense::hover());

    // Allow UIA callers (Cubit) to configure tail lines, incremental `since=<seq>`
    // delta reads, or selective `find=` / `regex=` searches (all lines by default or
    // `last=<X>`) via `ValuePattern.SetValue` on `Output tail lines (<name>)`.
    // Drain all queued SetValue requests for this node and apply the latest one.
    let mut new_query: Option<UiaOutputQuery> = None;
    drain_accesskit_set_values(ui, tail_lines_id.accesskit_id(), |val| {
        if let Some(parsed) = UiaOutputQuery::parse(val) {
            new_query = Some(parsed);
        }
        true
    });

    if let Some(q) = new_query {
        if cache.query != q {
            cache.query_val = q.display_value();
            cache.query = q;
            ui.ctx().request_repaint();
        }
    }

    if cache.session_name != ses.name {
        cache.session_name = ses.name.clone();
        cache.status_label = format!("Session status ({})", ses.name);
        cache.output_label = format!("Terminal output ({})", ses.name);
        cache.tail_lines_label = format!("Output tail lines ({})", ses.name);
        cache.panel_output_label = format!("Panel output ({})", ses.name);
        cache.status_author_id = format!("WinTin26.SessionStatus.{}", ses.name);
        cache.output_author_id = format!("WinTin26.TerminalOutput.{}", ses.name);
        cache.tail_lines_author_id = format!("WinTin26.OutputTailLines.{}", ses.name);
        cache.panel_output_author_id = format!("WinTin26.PanelOutput.{}", ses.name);
    }

    let buf_ver = ses.buffer.version();
    let seq = effective_seq(&ses.buffer);
    let pw = engine.is_password_mode_for(Some(ses_idx));
    let tick_sec = ses.tickstatus.then_some(engine.sec_to_tick);
    let aliases_len = ses.aliases.len();
    let actions_len = ses.actions.len();
    let vars_len = ses.myvars.len();
    let panel_log_seq = ses.panel_log_seq;
    let query_changed = cache.cached_query.as_ref() != Some(&cache.query);

    if cache.panel_log_seq != panel_log_seq {
        cache.panel_transcript = ses
            .panel_log
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
    }

    if cache.buffer_version != buf_ver
        || query_changed
        || cache.connected != ses.connected
        || cache.unread_lines != ses.unread_lines
        || cache.password_mode != pw
        || cache.tick_sec != tick_sec
        || cache.panel0 != engine.panels[0]
        || cache.panel1 != engine.panels[1]
        || cache.panel_log_seq != panel_log_seq
        || cache.aliases_len != aliases_len
        || cache.actions_len != actions_len
        || cache.vars_len != vars_len
        || cache.status_val.is_empty()
    {
        let last_nonempty = ses
            .buffer
            .lines()
            .iter()
            .rev()
            .find(|l| !l.plain.trim().is_empty())
            .map(|l| l.plain.as_str())
            .unwrap_or("");
        cache.status_val = format!(
            "session={}; host={}:{}; connected={}; password_mode={}; ver={}; seq={}; panel_seq={}; mode={}; lines={}; unread={}; tick={}; aliases={}; actions={}; vars={}; panel1={}; panel2={}; prompt={}",
            ses.name,
            ses.host,
            ses.port,
            ses.connected,
            pw,
            buf_ver,
            seq,
            panel_log_seq,
            cache.query.status_tag(),
            ses.buffer.len(),
            ses.unread_lines,
            tick_sec
                .map(|t| t.to_string())
                .unwrap_or_else(|| "off".to_string()),
            aliases_len,
            actions_len,
            vars_len,
            engine.panels[0],
            engine.panels[1],
            last_nonempty
        );
        if cache.buffer_version != buf_ver || query_changed {
            cache.transcript = cache.query.execute(&ses.buffer);
            cache.cached_query = Some(cache.query.clone());
        }
        cache.buffer_version = buf_ver;
        cache.connected = ses.connected;
        cache.unread_lines = ses.unread_lines;
        cache.password_mode = pw;
        cache.tick_sec = tick_sec;
        cache.panel0 = engine.panels[0].clone();
        cache.panel1 = engine.panels[1].clone();
        cache.panel_log_seq = panel_log_seq;
        cache.aliases_len = aliases_len;
        cache.actions_len = actions_len;
        cache.vars_len = vars_len;
    }

    ui.ctx().accesskit_node_builder(status_id, |node| {
        node.set_label(cache.status_label.as_str());
        node.set_author_id(cache.status_author_id.as_str());
        node.set_value(cache.status_val.as_str());
        node.set_read_only();
    });
    ui.ctx().accesskit_node_builder(output_id, |node| {
        node.set_label(cache.output_label.as_str());
        node.set_author_id(cache.output_author_id.as_str());
        node.set_value(cache.transcript.as_str());
        node.set_read_only();
    });
    ui.ctx().accesskit_node_builder(tail_lines_id, |node| {
        node.set_role(egui::accesskit::Role::TextInput);
        node.set_label(cache.tail_lines_label.as_str());
        node.set_author_id(cache.tail_lines_author_id.as_str());
        node.set_value(cache.query_val.as_str());
        node.add_action(egui::accesskit::Action::SetValue);
    });
    ui.ctx().accesskit_node_builder(panel_output_id, |node| {
        node.set_label(cache.panel_output_label.as_str());
        node.set_author_id(cache.panel_output_author_id.as_str());
        node.set_value(cache.panel_transcript.as_str());
        node.set_read_only();
    });
}

fn detached_viewport_id(ses_id: u64) -> ViewportId {
    ViewportId::from_hash_of(("wintin_detached_session", ses_id))
}

fn expose_console_uia_node(ui: &mut Ui, buf: &ScreenBuffer, salt: &str) {
    let zero_rect = Rect::from_min_size(ui.max_rect().min, Vec2::ZERO);
    let output_id = Id::unique((salt, "uia_console_output"));
    let _ = ui.interact(zero_rect, output_id, Sense::hover());
    let transcript = UiaOutputQuery::Tail(UIA_DEFAULT_TAIL_LINES).execute(buf);
    ui.ctx().accesskit_node_builder(output_id, |node| {
        node.set_label("Terminal output");
        node.set_value(transcript);
        node.set_read_only();
    });
}

fn apply_settings_to_engine(settings: &AppSettings, engine: &mut WinTinEngine) {
    if settings.auto_wrap_viewport {
        if engine.config.wrap_length < 120 {
            engine.config.set_wrap_length(settings.wrap_length.max(120));
        }
    } else {
        engine.config.set_wrap_length(settings.wrap_length.max(1000));
    }
    engine.config.msp_active = settings.msp_active;
    engine.config.msp_require_newline = settings.msp_require_newline;
    engine.config.msp_echo = settings.msp_echo;
    engine.config.msp_dir = settings.msp_dir.clone();
    for win in &mut engine.windows {
        win.buffer.set_max_lines(settings.max_scrollback_lines);
    }
    for ses in &mut engine.sessions {
        ses.buffer.set_max_lines(settings.max_scrollback_lines);
    }
}

#[cfg(windows)]
fn is_primary_mouse_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn is_primary_mouse_down() -> bool {
    false
}

#[cfg(windows)]
fn is_escape_pressed_os() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
    unsafe { (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn is_escape_pressed_os() -> bool {
    false
}

#[cfg(windows)]
fn get_global_cursor_pos(pixels_per_point: f32) -> Option<Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some(Pos2::new(
            pt.x as f32 / pixels_per_point,
            pt.y as f32 / pixels_per_point,
        ))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn get_global_cursor_pos(_pixels_per_point: f32) -> Option<Pos2> {
    None
}
