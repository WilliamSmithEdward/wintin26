//! Main `WinTinApp` shell uniting `WinTinEngine`, live TCP sessions, slim
//! charcoal chrome, multi-tab and detachable multi-window sessions, bottom-anchored
//! virtualized terminal viewports, per-session UIA automation nodes, and modals.

use crate::demo_mud::spawn_demo_mud_server;
use crate::dialogs::{show_active_modal, ActiveModal, DialogAction, ModalState, SettingsTab};
use crate::fonts::configure_fonts;
use crate::input_bar::{show_input_bar, InputBarAction, InputBarState};
use crate::panels::{show_inspector_drawer, InspectorAction, InspectorState, InspectorTab};
use crate::sound::SoundPlayer;
use crate::storage::{AppSettings, LaunchSpec};
use crate::terminal_view::{show_terminal_viewport, TerminalAction, TerminalViewState};
use crate::theme::{apply_style, chip, secondary_button, surface_frame, ThemePalette};
use egui::{
    Color32, Context, CornerRadius, Id, Key, Margin, Modifiers, RichText, Sense, Stroke, Ui, Vec2,
    ViewportBuilder, ViewportId,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wintin_core::msp::{resolve_safe_sound_path, MspAction};
use wintin_core::telnet::{net_channel, NetMessage, TcpTransport};
use wintin_core::{EngineEvent, ScreenBuffer, WinTinEngine, WIN_DEBUG, WIN_INPUT, WIN_MAIN};

/// Maximum plain-text lines exposed via each session's UIA `Terminal output` node.
const UIA_TRANSCRIPT_TAIL_LINES: usize = 80;

/// Top-level WinTin26 GUI application.
pub struct WinTinApp {
    pub engine: WinTinEngine,
    pub settings: AppSettings,
    pub palette: ThemePalette,
    pub sound: SoundPlayer,

    pub active_window_tab: usize,
    pub terminal_states: Vec<TerminalViewState>,
    pub session_terminal_states: HashMap<u64, TerminalViewState>,
    pub session_input_states: HashMap<u64, InputBarState>,
    pub session_titles: HashMap<u64, String>,
    pub detached_sessions: BTreeSet<u64>,

    pub input_state: InputBarState,
    pub inspector_state: InspectorState,
    pub modal_state: ModalState,

    pub persist_settings: bool,
    pub fixed_clock_override: Option<String>,
    pub quit_requested: bool,

    status_toast: Option<(String, Instant)>,
    last_visible_rows: usize,
    last_style_key: Option<(ThemePalette, u32, u32)>,
    fonts_initialized: bool,

    transports: HashMap<String, TcpTransport>,
    net_tx: Sender<NetMessage>,
    net_rx: Receiver<NetMessage>,
    egui_ctx: Option<Context>,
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
        app.input_state.request_focus = true;
        app
    }

    /// Construct a deterministic headless `WinTinApp` for `egui_kittest` GUI and
    /// visual snapshot tests (no filesystem persistence, no OS audio beeps).
    pub fn new_headless() -> Self {
        let settings = AppSettings::default();
        let mut app = Self::build_core(settings, false, None);
        app.sound = SoundPlayer::headless();
        app.fixed_clock_override = Some("12:34:56".to_string());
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
        let mut modal_state = ModalState::default();
        modal_state.connect_host = settings.last_host.clone();
        modal_state.connect_port = settings
            .last_port
            .filter(|&p| p > 0)
            .map(|p| p.to_string())
            .unwrap_or_default();

        Self {
            engine,
            settings,
            palette,
            sound: SoundPlayer::default(),
            active_window_tab: WIN_MAIN,
            terminal_states: vec![TerminalViewState::default(); num_wins],
            session_terminal_states: HashMap::new(),
            session_input_states: HashMap::new(),
            session_titles: HashMap::new(),
            detached_sessions: BTreeSet::new(),
            input_state: InputBarState::default(),
            inspector_state: InspectorState::default(),
            modal_state,
            persist_settings,
            fixed_clock_override: None,
            quit_requested: false,
            status_toast: None,
            last_visible_rows: 30,
            last_style_key: None,
            fonts_initialized: false,
            transports: HashMap::new(),
            net_tx,
            net_rx,
            egui_ctx,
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

    /// Poll background TCP sockets and advance the 1-second WinTin ticker.
    pub fn poll_background(&mut self) {
        let mut incoming = Vec::new();
        while let Ok(msg) = self.net_rx.try_recv() {
            incoming.push(msg);
        }

        for msg in incoming {
            match msg {
                NetMessage::Connected { session_name } => {
                    self.set_toast(format!("Connected: {session_name}"));
                }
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
                        .handle_session_closed(&session_name, Some(&reason));
                    self.process_engine_events();
                }
                NetMessage::Error {
                    session_name,
                    message,
                } => {
                    self.engine
                        .tintin_puts(&format!("#Network error ({session_name}): {message}"), None);
                }
            }
        }

        if self.fixed_clock_override.is_none() {
            self.engine.tick_now();
            self.process_engine_events();
        }

        // Prune detached/per-session UI state for closed sessions.
        let live_ids: BTreeSet<u64> = self.engine.sessions.iter().map(|s| s.id).collect();
        self.detached_sessions.retain(|id| live_ids.contains(id));
        self.session_terminal_states
            .retain(|id, _| live_ids.contains(id));
        self.session_input_states
            .retain(|id, _| live_ids.contains(id));
        self.session_titles.retain(|id, _| live_ids.contains(id));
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
                    let wake: Option<Box<dyn Fn() + Send + 'static>> =
                        self.egui_ctx.clone().map(|ctx| {
                            Box::new(move || {
                                ctx.request_repaint();
                            }) as Box<dyn Fn() + Send + 'static>
                        });
                    match TcpTransport::connect(
                        session_name.clone(),
                        &host,
                        port,
                        self.net_tx.clone(),
                        wake,
                    ) {
                        Ok(transport) => {
                            self.transports.insert(session_name.clone(), transport);
                            self.set_toast(format!("Connected: {host}:{port}"));
                        }
                        Err(err) => {
                            self.engine.handle_session_closed(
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
                            self.engine.handle_session_closed(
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
                EngineEvent::SplitModeChanged(on) => {
                    self.set_toast(if on { "Split on" } else { "Split off" });
                }
                EngineEvent::WindowOpened { id, title } => {
                    if id != WIN_MAIN && id != WIN_INPUT && id != WIN_DEBUG {
                        self.set_toast(format!("Window {id}: {title}"));
                    }
                }
                EngineEvent::QuitRequested => {
                    self.quit_requested = true;
                }
                EngineEvent::ShowSmartClient => {
                    self.settings.show_inspector = true;
                    self.inspector_state.tab = InspectorTab::SmartClient;
                }
            }
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    /// Launch a resolved MUD / Character profile (applying base + override scripts/commands).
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

                // Execute inherited base script + character override script, then inline commands.
                for script in &spec.script_files {
                    self.engine.submit_input_for_session(
                        Some(&unique_name),
                        &format!("#read {{{script}}}"),
                    );
                    self.process_engine_events();
                }
                for cmd in &spec.inline_commands {
                    self.engine
                        .submit_input_for_session(Some(&unique_name), cmd);
                    self.process_engine_events();
                }

                if spec.detached_window {
                    self.detached_sessions.insert(ses_id);
                    // Preserve the user's previous active tab in the main window when spawning a detached window.
                    if let Some(prev) = prev_active.filter(|&i| i < self.engine.sessions.len()) {
                        self.engine.active_session = Some(prev);
                    }
                } else {
                    self.active_window_tab = WIN_MAIN;
                    self.active_input_state_mut().request_focus = true;
                }
            }
            Err(err) => {
                self.engine.tintin_puts(&err, None);
            }
        }
    }

    pub fn launch_demo_mud(&mut self) {
        match spawn_demo_mud_server() {
            Ok(port) => {
                let mut spec = self.settings.quick_launch(
                    "demo".to_string(),
                    "127.0.0.1".to_string(),
                    port,
                    false,
                );
                spec.display_title = "Demo MUD".to_string();
                self.launch_spec(spec);
            }
            Err(err) => {
                self.engine
                    .tintin_puts(&format!("#Failed to start demo MUD: {err}"), None);
            }
        }
    }

    /// Detach a session by ID into its own independent OS window.
    pub fn detach_session(&mut self, ses_id: u64) {
        self.detached_sessions.insert(ses_id);
        // Switch main window active session to another docked session if one exists.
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

    /// Dock a detached session back into the main window's tab bar.
    pub fn dock_session(&mut self, ses_id: u64) {
        self.detached_sessions.remove(&ses_id);
        if let Some(idx) = self.engine.find_session_by_id(ses_id) {
            self.engine.active_session = Some(idx);
            self.active_window_tab = WIN_MAIN;
        }
    }

    /// Render the complete WinTin26 UI inside `ui` (shared by `eframe::App::ui`
    /// AND `egui_kittest::Harness`).
    pub fn render_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.sync_visuals(&ctx);
        self.poll_background();
        self.handle_global_shortcuts(&ctx);

        if let Some((_, ts)) = &self.status_toast {
            if ts.elapsed() > Duration::from_secs(4) {
                self.status_toast = None;
            }
        }

        // 1. Top Panel: Slim Menu Bar + Session/Window Tab Strip
        egui::Panel::top("wintin_top_bar")
            .frame(surface_frame(&self.palette, Margin::symmetric(10, 5)))
            .show(ui, |ui| {
                self.show_menu_bar(ui);
                ui.add_space(4.0);
                self.show_tab_strip(ui);
            });

        // 2. Bottom Panel: Status Bar
        egui::Panel::bottom("wintin_status_bar")
            .frame(
                egui::Frame::new()
                    .fill(self.palette.panel_bg())
                    .stroke(Stroke::new(1.0, self.palette.border()))
                    .inner_margin(Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| {
                self.show_status_bar(ui);
            });

        // 3. Bottom Panel (above status bar): Command Input Bar scoped to active docked session
        let modal_open = self.modal_state.active.is_some();
        let active_docked_idx = self.active_docked_session_index();
        let active_ses_id = active_docked_idx.map(|i| self.engine.sessions[i].id);
        let active_ses_name = active_docked_idx.map(|i| self.engine.sessions[i].name.clone());

        egui::Panel::bottom("wintin_input_bar")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let mut input_state = match active_ses_id {
                    Some(id) => self.session_input_states.remove(&id).unwrap_or_default(),
                    None => std::mem::take(&mut self.input_state),
                };

                let input_actions = show_input_bar(
                    ui,
                    &self.engine,
                    active_docked_idx,
                    "main_window",
                    &mut input_state,
                    &self.palette,
                    self.settings.font_size,
                    modal_open,
                );

                match active_ses_id {
                    Some(id) => {
                        self.session_input_states.insert(id, input_state);
                    }
                    None => {
                        self.input_state = input_state;
                    }
                }

                self.handle_input_actions(active_ses_name.as_deref(), active_ses_id, input_actions);
            });

        // Optional Split Input Log strip when `#split` is active
        if self.engine.splitting {
            egui::Panel::bottom("wintin_split_input_log")
                .resizable(true)
                .default_size(80.0)
                .min_size(48.0)
                .max_size(200.0)
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.terminal_bg())
                        .stroke(Stroke::new(1.0, self.palette.border()))
                        .inner_margin(Margin::symmetric(10, 4)),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Split Input")
                                .small()
                                .strong()
                                .color(self.palette.muted_fg()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Unsplit").clicked() {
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

        // 4. Collapsible Right Side Inspector Drawer (`Ctrl+D`)
        if self.settings.show_inspector {
            let max_drawer_w = (ui.available_width() * 0.45).max(260.0);
            egui::Panel::right("wintin_inspector_drawer")
                .resizable(true)
                .default_size(340.0)
                .min_size(260.0)
                .max_size(max_drawer_w)
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.panel_bg())
                        .stroke(Stroke::new(1.0, self.palette.border()))
                        .inner_margin(Margin::same(10)),
                )
                .show(ui, |ui| {
                    let inspector_actions = show_inspector_drawer(
                        ui,
                        &mut self.engine,
                        &mut self.inspector_state,
                        &self.palette,
                    );
                    for act in inspector_actions {
                        match act {
                            InspectorAction::RunCommand(cmd) => {
                                self.engine
                                    .submit_input_for_session(active_ses_name.as_deref(), &cmd);
                                self.process_engine_events();
                            }
                            InspectorAction::CloseDrawer => {
                                self.settings.show_inspector = false;
                                self.save_settings_if_enabled();
                                self.active_input_state_mut().request_focus = true;
                            }
                        }
                    }
                });
        }

        // 5. Central Panel: Bottom-Anchored Virtualized Terminal Viewport + UIA Telemetry Nodes
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.auto_fit_wrap_width(ui);

                let win_id = self.active_window_tab.min(self.engine.windows.len() - 1);
                let showing_session = win_id == WIN_MAIN && active_docked_idx.is_some();

                let (term_actions, visible_rows) = if let (true, Some(ses_idx), Some(ses_id)) =
                    (showing_session, active_docked_idx, active_ses_id)
                {
                    let mut view_state = self
                        .session_terminal_states
                        .remove(&ses_id)
                        .unwrap_or_default();
                    let salt = format!("term_ses_{ses_id}");
                    let res = show_terminal_viewport(
                        ui,
                        &salt,
                        &self.engine.sessions[ses_idx].buffer,
                        &mut view_state,
                        &self.palette,
                        self.settings.font_size,
                        self.settings.line_height_mult,
                        self.settings.raw_ansi_mode,
                    );
                    self.session_terminal_states.insert(ses_id, view_state);
                    expose_session_uia_nodes(ui, &self.engine, ses_idx, &salt);
                    res
                } else {
                    let salt = format!("term_win_{win_id}");
                    let res = show_terminal_viewport(
                        ui,
                        &salt,
                        &self.engine.windows[win_id].buffer,
                        &mut self.terminal_states[win_id],
                        &self.palette,
                        self.settings.font_size,
                        self.settings.line_height_mult,
                        self.settings.raw_ansi_mode,
                    );
                    expose_console_uia_node(ui, &self.engine.windows[win_id].buffer, &salt);
                    res
                };

                self.last_visible_rows = visible_rows;
                self.handle_terminal_actions(&ctx, active_docked_idx, win_id, modal_open, term_actions);
            });

        // 6. Active Modal Dialog
        let dialog_actions =
            show_active_modal(&ctx, &mut self.modal_state, &mut self.settings, &self.palette);
        for act in dialog_actions {
            match act {
                DialogAction::Launch(spec) => {
                    self.launch_spec(spec);
                }
                DialogAction::LaunchDemoMud => {
                    self.launch_demo_mud();
                    self.active_input_state_mut().request_focus = true;
                }
                DialogAction::SettingsChanged { reload_fonts } => {
                    self.palette = self.settings.effective_palette();
                    apply_settings_to_engine(&self.settings, &mut self.engine);
                    if reload_fonts {
                        configure_fonts(&ctx, &self.settings.font_family);
                    }
                    self.save_settings_if_enabled();
                }
                DialogAction::TestBell => {
                    self.sound.play_bell();
                    self.set_toast("Bell");
                }
                DialogAction::BrowseMspDir => {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.settings.msp_dir = dir.to_string_lossy().to_string();
                        apply_settings_to_engine(&self.settings, &mut self.engine);
                        self.save_settings_if_enabled();
                    }
                }
            }
        }

        // 7. Detached Multi-Window Sessions (independent native OS windows for UIA / dual-boxing)
        self.render_detached_windows(&ctx);
    }

    fn render_detached_windows(&mut self, ctx: &Context) {
        let detached_ids: Vec<u64> = self.detached_sessions.iter().copied().collect();
        for ses_id in detached_ids {
            let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
                continue;
            };
            let ses_name = self.engine.sessions[ses_idx].name.clone();
            let ses_host = self.engine.sessions[ses_idx].host.clone();
            let ses_port = self.engine.sessions[ses_idx].port;
            let disp_title = self
                .session_titles
                .get(&ses_id)
                .cloned()
                .unwrap_or_else(|| ses_name.clone());
            let title = format!("WinTin26 - {disp_title} ({ses_host}:{ses_port})");
            let vp_id = ViewportId::from_hash_of(("wintin_detached_session", ses_id));

            let builder = ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(Vec2::new(920.0, 640.0))
                .with_min_inner_size(Vec2::new(480.0, 320.0));

            let mut should_dock = false;
            let mut should_disconnect = false;

            ctx.show_viewport_immediate(vp_id, builder, |ui, _class| {
                let vp_ctx = ui.ctx().clone();
                if vp_ctx.input(|i| i.viewport().close_requested()) {
                    should_dock = true;
                }

                // Clear unread counter while visible in its own window.
                if let Some(idx) = self.engine.find_session_by_id(ses_id) {
                    self.engine.sessions[idx].unread_lines = 0;
                }

                // Handle Ctrl+F inside the detached window.
                if vp_ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                    self.session_terminal_states
                        .entry(ses_id)
                        .or_default()
                        .open_search();
                }

                let salt = format!("detached_ses_{ses_id}");

                // Slim top bar inside detached window
                egui::Panel::top(format!("{salt}_top"))
                    .frame(surface_frame(&self.palette, Margin::symmetric(10, 5)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
                            ui.painter()
                                .circle_filled(r.center(), 4.0, self.palette.success());
                            ui.label(
                                RichText::new(format!("{disp_title} ({ses_host}:{ses_port})"))
                                    .strong(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(secondary_button("Disconnect", &self.palette))
                                        .clicked()
                                    {
                                        should_disconnect = true;
                                    }
                                    if ui.add(secondary_button("Dock", &self.palette)).clicked() {
                                        should_dock = true;
                                    }
                                },
                            );
                        });
                    });

                // Dedicated per-session command input bar (isolated UIA target!)
                egui::Panel::bottom(format!("{salt}_input"))
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let cur_idx = self.engine.find_session_by_id(ses_id);
                        let mut input_state = self
                            .session_input_states
                            .remove(&ses_id)
                            .unwrap_or_default();
                        let input_actions = show_input_bar(
                            ui,
                            &self.engine,
                            cur_idx,
                            &salt,
                            &mut input_state,
                            &self.palette,
                            self.settings.font_size,
                            false,
                        );
                        self.session_input_states.insert(ses_id, input_state);
                        self.handle_input_actions(Some(&ses_name), Some(ses_id), input_actions);
                    });

                // Dedicated terminal viewport + UIA telemetry nodes
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        if let Some(cur_idx) = self.engine.find_session_by_id(ses_id) {
                            let mut view_state = self
                                .session_terminal_states
                                .remove(&ses_id)
                                .unwrap_or_default();
                            let (term_actions, _) = show_terminal_viewport(
                                ui,
                                &salt,
                                &self.engine.sessions[cur_idx].buffer,
                                &mut view_state,
                                &self.palette,
                                self.settings.font_size,
                                self.settings.line_height_mult,
                                self.settings.raw_ansi_mode,
                            );
                            self.session_terminal_states.insert(ses_id, view_state);
                            expose_session_uia_nodes(ui, &self.engine, cur_idx, &salt);
                            self.handle_terminal_actions(
                                &vp_ctx,
                                Some(cur_idx),
                                WIN_MAIN,
                                false,
                                term_actions,
                            );
                        }
                    });
            });

            if should_disconnect {
                self.detached_sessions.remove(&ses_id);
                self.engine
                    .handle_session_closed(&ses_name, Some("Closed by user"));
                self.process_engine_events();
            } else if should_dock {
                self.dock_session(ses_id);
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
                        self.session_terminal_states
                            .entry(id)
                            .or_default()
                            .jump_to_bottom();
                    } else if let Some(st) = self.terminal_states.get_mut(self.active_window_tab) {
                        st.jump_to_bottom();
                    }
                }
                InputBarAction::TriggerMacro(vk) => {
                    self.engine.trigger_key_macro_for_session(target_session, &vk);
                    self.process_engine_events();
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
                    } else {
                        let total = self.engine.windows[self.active_window_tab].buffer.len();
                        self.terminal_states[self.active_window_tab].page_scroll(
                            true,
                            self.last_visible_rows,
                            total,
                        );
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
                    } else {
                        let total = self.engine.windows[self.active_window_tab].buffer.len();
                        self.terminal_states[self.active_window_tab].page_scroll(
                            false,
                            self.last_visible_rows,
                            total,
                        );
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
        modal_open: bool,
        actions: Vec<TerminalAction>,
    ) {
        for act in actions {
            match act {
                TerminalAction::CopyText(txt) => {
                    ctx.copy_text(txt);
                    self.set_toast("Copied");
                }
                TerminalAction::SaveSelectionToFile(txt) => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Text files", &["txt", "log"])
                        .set_file_name("selection.txt")
                        .save_file()
                    {
                        if std::fs::write(&path, txt).is_ok() {
                            self.set_toast(format!("Saved: {}", path.display()));
                        }
                    }
                }
                TerminalAction::ClearBuffer => {
                    if let Some(idx) = ses_idx.filter(|&i| i < self.engine.sessions.len()) {
                        self.engine.sessions[idx].buffer.clear();
                    } else {
                        self.engine.windows[win_id].buffer.clear();
                    }
                    self.set_toast("Cleared");
                }
                TerminalAction::FocusInput => {
                    if !modal_open {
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
                }
                TerminalAction::OpenUrl(url) => {
                    ctx.copy_text(url.clone());
                    self.set_toast(format!("Copied URL: {url}"));
                }
            }
        }
    }

    fn auto_fit_wrap_width(&mut self, ui: &mut Ui) {
        if !self.settings.auto_wrap_viewport {
            return;
        }
        let mono = egui::FontId::monospace(self.settings.font_size);
        let cw = ui.fonts_mut(|f| f.glyph_width(&mono, 'W').max(7.0));
        let cols = (((ui.available_width() - 28.0) / cw).floor() as usize).clamp(40, 240);
        if self.engine.config.wrap_length != cols {
            self.engine.config.set_wrap_length(cols);
        }
    }

    fn active_docked_session_index(&self) -> Option<usize> {
        if let Some(idx) = self.engine.active_session {
            if let Some(ses) = self.engine.sessions.get(idx) {
                if !self.detached_sessions.contains(&ses.id) {
                    return Some(idx);
                }
            }
        }
        self.engine
            .sessions
            .iter()
            .enumerate()
            .find(|(_, s)| !self.detached_sessions.contains(&s.id))
            .map(|(i, _)| i)
    }

    fn active_input_state_mut(&mut self) -> &mut InputBarState {
        if let Some(idx) = self.active_docked_session_index() {
            let id = self.engine.sessions[idx].id;
            self.session_input_states.entry(id).or_default()
        } else {
            &mut self.input_state
        }
    }

    fn active_terminal_state_mut(&mut self) -> &mut TerminalViewState {
        if self.active_window_tab == WIN_MAIN {
            if let Some(idx) = self.active_docked_session_index() {
                let id = self.engine.sessions[idx].id;
                return self.session_terminal_states.entry(id).or_default();
            }
        }
        &mut self.terminal_states[self.active_window_tab]
    }

    fn active_buffer(&self) -> &ScreenBuffer {
        if self.active_window_tab == WIN_MAIN {
            if let Some(idx) = self.active_docked_session_index() {
                return &self.engine.sessions[idx].buffer;
            }
        }
        &self.engine.windows[self.active_window_tab].buffer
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
        let mut open_connect = false;
        let mut toggle_inspector = false;
        let mut open_search = false;
        let mut close_search = false;
        let mut copy_sel = false;
        let mut select_all = false;
        let mut typed_unfocused = String::new();
        let mut zoom_delta: f32 = 0.0;
        let mut zoom_reset = false;

        let any_text_focused = ctx.egui_wants_keyboard_input();
        let modal_open = self.modal_state.active.is_some();
        let search_open = self.active_terminal_state_mut().search_open;

        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::K) {
                open_connect = true;
            }
            if !modal_open && i.consume_key(Modifiers::COMMAND, Key::D) {
                toggle_inspector = true;
            }
            if !modal_open && i.consume_key(Modifiers::COMMAND, Key::F) {
                open_search = true;
            }
            if !modal_open
                && search_open
                && !any_text_focused
                && i.consume_key(Modifiers::NONE, Key::Escape)
            {
                close_search = true;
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
            if !any_text_focused && !modal_open && i.consume_key(Modifiers::COMMAND, Key::C) {
                copy_sel = true;
            }
            if !any_text_focused && !modal_open && i.consume_key(Modifiers::COMMAND, Key::A) {
                select_all = true;
            }
            let pointer_clicking =
                i.pointer.any_pressed() || i.pointer.any_click() || i.pointer.any_released();
            if !any_text_focused && !modal_open && !pointer_clicking {
                for ev in &i.events {
                    if let egui::Event::Text(t) = ev {
                        typed_unfocused.push_str(t);
                    }
                }
            }
        });

        if open_connect {
            if self.modal_state.active == Some(ActiveModal::Connect) {
                self.modal_state.connect_focus_host = true;
            } else {
                self.modal_state.open_connect(&self.settings);
            }
        }
        if toggle_inspector {
            self.settings.show_inspector = !self.settings.show_inspector;
            self.save_settings_if_enabled();
        }
        if open_search {
            self.active_terminal_state_mut().open_search();
        }
        if close_search {
            self.active_terminal_state_mut().close_search();
        }
        if copy_sel {
            let txt = if self.active_window_tab == WIN_MAIN {
                if let Some(idx) = self.active_docked_session_index() {
                    let id = self.engine.sessions[idx].id;
                    self.session_terminal_states
                        .get(&id)
                        .and_then(|st| st.selected_text(&self.engine.sessions[idx].buffer))
                } else {
                    self.terminal_states[WIN_MAIN]
                        .selected_text(&self.engine.windows[WIN_MAIN].buffer)
                }
            } else {
                self.terminal_states[self.active_window_tab]
                    .selected_text(&self.engine.windows[self.active_window_tab].buffer)
            };
            if let Some(txt) = txt {
                ctx.copy_text(txt);
                self.set_toast("Copied");
            }
        }
        if select_all {
            let buf_copy_len_info = self.active_buffer().clone();
            self.active_terminal_state_mut()
                .select_all(&buf_copy_len_info);
        }
        if !typed_unfocused.is_empty() {
            let st = self.active_input_state_mut();
            st.text.push_str(&typed_unfocused);
            st.request_focus = true;
            st.move_cursor_to_end = true;
        }
        if zoom_delta != 0.0 {
            self.settings.font_size = (self.settings.font_size + zoom_delta).clamp(11.0, 26.0);
            self.save_settings_if_enabled();
        } else if zoom_reset {
            self.settings.font_size = 15.0;
            self.save_settings_if_enabled();
        }
    }

    fn show_menu_bar(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            let mut quick_launch: Option<LaunchSpec> = None;

            ui.menu_button("File", |ui| {
            if !self.settings.profiles.is_empty() {
                ui.menu_button("Quick Connect", |ui| {
                    for prof in &self.settings.profiles {
                        if prof.characters.is_empty() {
                            if ui.button(&prof.name).clicked() {
                                quick_launch =
                                    Some(prof.resolve_launch(&self.settings.global, None, false));
                                ui.close();
                            }
                        } else {
                            ui.menu_button(&prof.name, |ui| {
                                if ui
                                    .button(format!("{} ({}:{})", prof.name, prof.host, prof.port))
                                    .clicked()
                                {
                                    quick_launch = Some(prof.resolve_launch(
                                        &self.settings.global,
                                        None,
                                        false,
                                    ));
                                    ui.close();
                                }
                                ui.separator();
                                for (c_idx, ch) in prof.characters.iter().enumerate() {
                                    if ui.button(&ch.name).clicked() {
                                        quick_launch = Some(prof.resolve_launch(
                                            &self.settings.global,
                                            Some(c_idx),
                                            false,
                                        ));
                                        ui.close();
                                    }
                                    if ui.button(format!("{} (New Window)", ch.name)).clicked() {
                                        quick_launch = Some(prof.resolve_launch(
                                            &self.settings.global,
                                            Some(c_idx),
                                            true,
                                        ));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                });
                ui.separator();
            }
                if ui.button("Connect...   Ctrl+K").clicked() {
                    self.modal_state.open_connect(&self.settings);
                    ui.close();
                }
                if ui.button("Profiles & Characters...").clicked() {
                    self.modal_state.open_profiles(&self.settings);
                    ui.close();
                }
                if ui.button("Demo MUD").clicked() {
                    self.launch_demo_mud();
                    ui.close();
                }
                ui.separator();
                if ui.button("Read Script (#read)...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("WinTin scripts", &["tin", "txt", "rc", "src"])
                        .pick_file()
                    {
                        self.engine
                            .submit_input(&format!("#read {{{}}}", path.display()));
                        self.process_engine_events();
                    }
                    ui.close();
                }
                if ui.button("Write Definitions (#write)...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("WinTin scripts", &["tin", "txt"])
                        .set_file_name("wintin26.tin")
                        .save_file()
                    {
                        self.engine
                            .submit_input(&format!("#write {{{}}}", path.display()));
                        self.process_engine_events();
                    }
                    ui.close();
                }
                let is_logging = self
                    .engine
                    .active_session()
                    .is_some_and(|s| s.logfile.is_some());
                let log_label = if is_logging {
                    "Stop Log (#log)"
                } else {
                    "Start Log (#log)..."
                };
                if ui
                    .add_enabled(
                        self.engine.active_session.is_some(),
                        egui::Button::new(log_label),
                    )
                    .clicked()
                {
                    if is_logging {
                        self.engine.submit_input("#log");
                    } else if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Log files", &["log", "txt"])
                        .set_file_name("session.log")
                        .save_file()
                    {
                        self.engine
                            .submit_input(&format!("#log {{{}}}", path.display()));
                    }
                    self.process_engine_events();
                    ui.close();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    self.quit_requested = true;
                    ui.close();
                }
            });

            ui.menu_button("Edit", |ui| {
                let has_sel = self.active_terminal_state_mut().has_selection();
                if ui
                    .add_enabled(has_sel, egui::Button::new("Copy   Ctrl+C"))
                    .clicked()
                {
                    let buf = self.active_buffer().clone();
                    if let Some(txt) = self.active_terminal_state_mut().selected_text(&buf) {
                        ui.ctx().copy_text(txt);
                        self.set_toast("Copied");
                    }
                    ui.close();
                }
                if ui.button("Select All   Ctrl+A").clicked() {
                    let buf = self.active_buffer().clone();
                    self.active_terminal_state_mut().select_all(&buf);
                    ui.close();
                }
                ui.separator();
                if ui.button("Find   Ctrl+F").clicked() {
                    self.active_terminal_state_mut().open_search();
                    ui.close();
                }
                if ui.button("Clear Output").clicked() {
                    if self.active_window_tab == WIN_MAIN {
                        if let Some(idx) = self.active_docked_session_index() {
                            self.engine.sessions[idx].buffer.clear();
                        } else {
                            self.engine.windows[WIN_MAIN].buffer.clear();
                        }
                    } else {
                        self.engine.windows[self.active_window_tab].buffer.clear();
                    }
                    self.active_terminal_state_mut().clear_selection();
                    ui.close();
                }
                ui.separator();
                if ui.button("MSP Sound...").clicked() {
                    self.modal_state.active = Some(ActiveModal::MspOptions);
                    ui.close();
                }
            });

            ui.menu_button("View", |ui| {
                if ui.button("Settings...").clicked() {
                    self.modal_state.settings_tab = SettingsTab::Display;
                    self.modal_state.active = Some(ActiveModal::Settings);
                    ui.close();
                }
                if ui
                    .checkbox(&mut self.settings.show_inspector, "Inspector   Ctrl+D")
                    .changed()
                {
                    self.save_settings_if_enabled();
                }
                if ui
                    .checkbox(&mut self.settings.raw_ansi_mode, "Raw ANSI")
                    .changed()
                {
                    self.save_settings_if_enabled();
                }
            });

            ui.menu_button("Session", |ui| {
                if let Some(idx) = self.active_docked_session_index() {
                    let ses_id = self.engine.sessions[idx].id;
                    if ui.button("Pop Out to Window").clicked() {
                        self.detach_session(ses_id);
                        ui.close();
                    }
                    ui.separator();
                }

                let mut sw = self.engine.config.speedwalk;
                if ui.checkbox(&mut sw, "Speedwalk").changed() {
                    self.engine.submit_input("#speedwalk");
                    self.process_engine_events();
                }
                let mut ec = self.engine.config.echo;
                if ui.checkbox(&mut ec, "Echo Debug").changed() {
                    self.engine.submit_input("#echo");
                    self.process_engine_events();
                }
                let mut ps = self.engine.config.presub;
                if ui.checkbox(&mut ps, "Pre-Sub Actions").changed() {
                    self.engine.submit_input("#presub");
                    self.process_engine_events();
                }
                let mut ts = self.engine.config.togglesubs;
                if ui.checkbox(&mut ts, "Ignore Substitutes").changed() {
                    self.engine.submit_input("#togglesubs");
                    self.process_engine_events();
                }
                let mut vb = self.engine.config.verbatim;
                if ui.checkbox(&mut vb, "Verbatim").changed() {
                    self.engine.submit_input("#verbatim");
                    self.process_engine_events();
                }
                let mut sp = self.engine.splitting;
                if ui.checkbox(&mut sp, "Split Input").changed() {
                    let cmd = if sp { "#split" } else { "#unsplit" };
                    self.engine.submit_input(cmd);
                    self.process_engine_events();
                }

                if let Some((mut ign, mut tick)) = self
                    .engine
                    .active_session()
                    .map(|s| (s.ignore, s.tickstatus))
                {
                    ui.separator();
                    if ui.checkbox(&mut ign, "Ignore Actions").changed() {
                        self.engine.submit_input("#ignore");
                        self.process_engine_events();
                    }
                    if ui.checkbox(&mut tick, "Ticker").changed() {
                        let cmd = if tick { "#tickon" } else { "#tickoff" };
                        self.engine.submit_input(cmd);
                        self.process_engine_events();
                    }
                    ui.separator();
                    if ui.button("Disconnect (#zap)").clicked() {
                        self.engine.submit_input("#zap");
                        self.process_engine_events();
                        ui.close();
                    }
                }
            });

            ui.menu_button("Help", |ui| {
                if ui.button("Commands (#help)").clicked() {
                    self.engine.submit_input("#help");
                    self.process_engine_events();
                    ui.close();
                }
                if ui.button("Shortcuts...").clicked() {
                    self.modal_state.active = Some(ActiveModal::Shortcuts);
                    ui.close();
                }
                ui.separator();
                if ui.button("About WinTin26...").clicked() {
                    self.modal_state.active = Some(ActiveModal::About);
                    ui.close();
                }
            });

            if let Some(spec) = quick_launch {
                self.launch_spec(spec);
            }
        });
    }

    fn show_tab_strip(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let docked_sessions: Vec<(usize, u64, String, String, bool, usize)> = self
                .engine
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| !self.detached_sessions.contains(&s.id))
                .map(|(i, s)| {
                    let tab_label = self
                        .session_titles
                        .get(&s.id)
                        .cloned()
                        .unwrap_or_else(|| s.name.clone());
                    (
                        i,
                        s.id,
                        s.name.clone(),
                        tab_label,
                        self.active_docked_session_index() == Some(i)
                            && self.active_window_tab == WIN_MAIN,
                        s.unread_lines,
                    )
                })
                .collect();

            if docked_sessions.is_empty() {
                let active = self.active_window_tab == WIN_MAIN;
                self.tab_pill(
                    ui,
                    active,
                    Some(self.palette.muted_fg()),
                    "Console",
                    0,
                    false,
                    None,
                    |app| app.active_window_tab = WIN_MAIN,
                    |_| {},
                );
            } else {
                for (_idx, ses_id, name, tab_label, is_active, unread) in docked_sessions {
                    let close_name = name.clone();
                    let click_name = name.clone();
                    self.tab_pill(
                        ui,
                        is_active,
                        Some(self.palette.success()),
                        &tab_label,
                        unread,
                        true,
                        Some(ses_id),
                        move |app| {
                            app.active_window_tab = WIN_MAIN;
                            if app.engine.active_session_name() != Some(click_name.as_str()) {
                                app.engine.activate_session(&click_name);
                                app.process_engine_events();
                            }
                        },
                        move |app| {
                            app.engine
                                .handle_session_closed(&close_name, Some("Closed by user"));
                            app.process_engine_events();
                        },
                    );
                }
            }

            // Detached sessions indicator chips (click to dock back into main window)
            let detached_list: Vec<(u64, String)> = self
                .engine
                .sessions
                .iter()
                .filter(|s| self.detached_sessions.contains(&s.id))
                .map(|s| (s.id, s.name.clone()))
                .collect();
            for (ses_id, name) in detached_list {
                if ui
                    .add(secondary_button(&format!("{name} [Win]"), &self.palette))
                    .on_hover_text("Click to dock back into main window")
                    .clicked()
                {
                    self.dock_session(ses_id);
                }
            }

            // Open Child Output Windows (`1..=9`)
            let open_children: Vec<(usize, String, usize)> = self
                .engine
                .windows
                .iter()
                .filter(|w| w.open && w.id >= 1 && w.id <= 9)
                .map(|w| (w.id, w.title.clone(), w.unread_lines))
                .collect();

            for (win_id, title, unread) in open_children {
                let is_active = self.active_window_tab == win_id;
                self.tab_pill(
                    ui,
                    is_active,
                    Some(self.palette.muted_fg()),
                    &format!("#{win_id} {title}"),
                    unread,
                    true,
                    None,
                    move |app| {
                        app.active_window_tab = win_id;
                        app.engine.windows[win_id].unread_lines = 0;
                    },
                    move |app| {
                        app.engine.windows[win_id].open = false;
                        if app.active_window_tab == win_id {
                            app.active_window_tab = WIN_MAIN;
                        }
                    },
                );
            }

            if ui
                .add(secondary_button("+ Connect", &self.palette))
                .on_hover_text("Ctrl+K")
                .clicked()
            {
                self.modal_state.open_connect(&self.settings);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn tab_pill<F, C>(
        &mut self,
        ui: &mut Ui,
        active: bool,
        dot_color: Option<Color32>,
        label: &str,
        unread: usize,
        closable: bool,
        detachable_ses_id: Option<u64>,
        on_click: F,
        on_close: C,
    ) where
        F: FnOnce(&mut Self),
        C: FnOnce(&mut Self),
    {
        let fill = if active {
            self.palette.elevated_bg()
        } else {
            self.palette.panel_bg()
        };
        let stroke_col = if active {
            self.palette.muted_fg()
        } else {
            self.palette.border()
        };

        let mut clicked = false;
        let mut closed = false;
        let mut pop_out = false;

        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke_col))
            .corner_radius(CornerRadius::same(5))
            .inner_margin(Margin::symmetric(9, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(col) = dot_color {
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::new(7.0, 7.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.5, col);
                    }
                    let txt = RichText::new(label).color(if active {
                        self.palette.terminal_fg()
                    } else {
                        self.palette.muted_fg()
                    });
                    let lbl_resp = ui.add(egui::Label::new(txt).sense(Sense::click()));
                    if lbl_resp.clicked() {
                        clicked = true;
                    }
                    if let Some(ses_id) = detachable_ses_id {
                        lbl_resp.context_menu(|ui| {
                            if ui.button("Pop Out to Window").clicked() {
                                pop_out = true;
                                ui.close();
                            }
                            if ui.button("Disconnect").clicked() {
                                closed = true;
                                ui.close();
                            }
                        });
                        let _ = ses_id;
                    }
                    if unread > 0 && !active {
                        chip(ui, &unread.to_string(), self.palette.terminal_fg(), &self.palette);
                    }
                    if closable
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").color(self.palette.muted_fg()),
                                )
                                .frame(false),
                            )
                            .clicked()
                    {
                        closed = true;
                    }
                });
            });

        if pop_out {
            if let Some(ses_id) = detachable_ses_id {
                self.detach_session(ses_id);
            }
        } else if closed {
            on_close(self);
        } else if clicked {
            on_click(self);
        }
    }

    fn show_status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(idx) = self.active_docked_session_index() {
                let ses = &self.engine.sessions[idx];
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 4.0, self.palette.success());
                ui.label(
                    RichText::new(format!("{} ({}:{})", ses.name, ses.host, ses.port))
                        .small()
                        .color(self.palette.terminal_fg()),
                );
            } else {
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 4.0, self.palette.muted_fg());
                ui.label(RichText::new("Offline").small().color(self.palette.muted_fg()));
            }

            if self.engine.config.speedwalk {
                chip(ui, "SW", self.palette.muted_fg(), &self.palette);
            }
            if self.engine.config.verbatim {
                chip(ui, "VERB", self.palette.terminal_fg(), &self.palette);
            }
            if self.engine.active_session().is_some_and(|s| s.logfile.is_some()) {
                chip(ui, "LOG", self.palette.success(), &self.palette);
            }
            if self.engine.active_session().is_some_and(|s| s.ignore) {
                chip(ui, "IGN", self.palette.danger(), &self.palette);
            }
            chip(
                ui,
                &format!("WRAP {}", self.engine.config.wrap_length),
                self.palette.muted_fg(),
                &self.palette,
            );

            if let Some((toast, _)) = &self.status_toast {
                ui.separator();
                ui.label(RichText::new(toast).small().color(self.palette.terminal_fg()));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let clock_str = self
                    .fixed_clock_override
                    .clone()
                    .unwrap_or_else(format_local_hms);
                ui.label(
                    RichText::new(clock_str)
                        .small()
                        .monospace()
                        .color(self.palette.muted_fg()),
                );

                ui.separator();
                let line_count = self.active_buffer().len();
                ui.label(
                    RichText::new(format!("{line_count} lines"))
                        .small()
                        .color(self.palette.muted_fg()),
                );

                if self.engine.active_session().is_some_and(|s| s.tickstatus) {
                    ui.separator();
                    let secs = self.engine.sec_to_tick;
                    let col = if secs <= 3 {
                        self.palette.warning()
                    } else {
                        self.palette.muted_fg()
                    };
                    chip(ui, &format!("TICK {secs:02}s"), col, &self.palette);
                }

                for idx in [1usize, 0usize] {
                    if !self.engine.panels[idx].is_empty() {
                        ui.separator();
                        chip(
                            ui,
                            &self.engine.panels[idx],
                            self.palette.terminal_fg(),
                            &self.palette,
                        );
                    }
                }
            });
        });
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
/// so AI agents (such as Cubit) can read game state and recent plain-text output directly
/// without OCR.
fn expose_session_uia_nodes(ui: &mut Ui, engine: &WinTinEngine, ses_idx: usize, salt: &str) {
    let Some(ses) = engine.sessions.get(ses_idx) else {
        return;
    };
    let rect = ui.max_rect();
    let status_id = Id::unique((salt, "uia_session_status"));
    let output_id = Id::unique((salt, "uia_terminal_output"));

    let _ = ui.interact(rect, status_id, Sense::hover());
    let _ = ui.interact(rect, output_id, Sense::hover());

    let last_nonempty = ses
        .buffer
        .lines()
        .iter()
        .rev()
        .find(|l| !l.plain.trim().is_empty())
        .map(|l| l.plain.as_str())
        .unwrap_or("");
    let status_val = format!(
        "session={}; host={}:{}; connected={}; password_mode={}; lines={}; unread={}; tick={}; panel1={}; panel2={}; prompt={}",
        ses.name,
        ses.host,
        ses.port,
        ses.connected,
        engine.is_password_mode_for(Some(ses_idx)),
        ses.buffer.len(),
        ses.unread_lines,
        if ses.tickstatus {
            engine.sec_to_tick.to_string()
        } else {
            "off".to_string()
        },
        engine.panels[0],
        engine.panels[1],
        last_nonempty
    );

    let transcript = tail_plain_transcript(&ses.buffer, UIA_TRANSCRIPT_TAIL_LINES);
    let status_label = format!("Session status ({})", ses.name);
    let output_label = format!("Terminal output ({})", ses.name);

    ui.ctx().accesskit_node_builder(status_id, |node| {
        node.set_label(status_label);
        node.set_value(status_val);
        node.set_read_only();
    });
    ui.ctx().accesskit_node_builder(output_id, |node| {
        node.set_label(output_label);
        node.set_value(transcript);
        node.set_read_only();
    });
}

fn expose_console_uia_node(ui: &mut Ui, buf: &ScreenBuffer, salt: &str) {
    let rect = ui.max_rect();
    let output_id = Id::unique((salt, "uia_console_output"));
    let _ = ui.interact(rect, output_id, Sense::hover());
    let transcript = tail_plain_transcript(buf, UIA_TRANSCRIPT_TAIL_LINES);
    ui.ctx().accesskit_node_builder(output_id, |node| {
        node.set_label("Terminal output");
        node.set_value(transcript);
        node.set_read_only();
    });
}

fn tail_plain_transcript(buf: &ScreenBuffer, max_lines: usize) -> String {
    let total = buf.len();
    let start = total.saturating_sub(max_lines);
    let mut out = String::new();
    for (idx, line) in buf.lines().iter().skip(start).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&line.plain);
    }
    out
}

fn apply_settings_to_engine(settings: &AppSettings, engine: &mut WinTinEngine) {
    engine.config.set_wrap_length(settings.wrap_length);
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

fn format_local_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day_secs = secs % 86_400;
    let h = day_secs / 3600;
    let m = (day_secs % 3600) / 60;
    let s = day_secs % 60;
    format!("{h:02}:{m:02}:{s:02} UTC")
}
