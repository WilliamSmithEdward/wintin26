//! Main `WinTinApp` shell:
//! - Single slim top bar with vector `[| ]` sidebar toggle (`Ctrl+B`)
//! - Collapsible left sidebar (`Profiles`, `Inspect`, `Session`, `Settings`)
//! - Recursive split-pane dock tree (`DockState`) with draggable, stackable tabs
//!   and a 5-way drop compass (`Center`, `Left`, `Right`, `Top`, `Bottom`)
//! - Detachable native OS windows (`WinTin26 - <title> (<host>:<port>)`)
//! - Per-session UIA / AccessKit nodes (`Command input`, `Send`, `Session status`, `Terminal output`)

use crate::dock::{
    handle_splitter, paint_five_way_compass, DockNode, DockState, DropZone, SplitDir, TabId,
};
use crate::fonts::configure_fonts;
use crate::input_bar::{show_input_bar, InputBarAction, InputBarState};
use crate::sidebar::{
    show_profile_editor_tab, show_sidebar, ProfileSelection, SidebarAction, SidebarState,
    SidebarTab,
};
use crate::sound::SoundPlayer;
use crate::storage::{AppSettings, LaunchSpec};
use crate::terminal_view::{show_terminal_viewport, TerminalAction, TerminalViewState};
use crate::theme::{
    apply_style, chip, primary_button, secondary_button, sidebar_toggle_button, surface_frame,
    ThemePalette,
};
use egui::{
    Color32, Context, CornerRadius, Id, Key, Margin, Modifiers, Pos2, Rect, RichText, Sense,
    Stroke, Ui, Vec2, ViewportBuilder, ViewportId,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use wintin_core::msp::{resolve_safe_sound_path, MspAction};
use wintin_core::telnet::{net_channel, NetMessage, TcpTransport};
use wintin_core::{EngineEvent, ScreenBuffer, WinTinEngine, WIN_INPUT, WIN_MAIN};

/// Maximum plain-text lines exposed via each session's UIA `Terminal output` node.
const UIA_TRANSCRIPT_TAIL_LINES: usize = 80;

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
    pub detached_sessions: BTreeSet<u64>,
    pub input_state: InputBarState,

    pub persist_settings: bool,
    pub headless_mode: bool,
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
            detached_sessions: BTreeSet::new(),
            input_state: InputBarState::default(),
            persist_settings,
            headless_mode: false,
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

    /// Ensure dock tabs stay synchronized with live sessions and open child windows.
    pub fn sync_dock_tabs(&mut self) {
        let live_ids: BTreeSet<u64> = self.engine.sessions.iter().map(|s| s.id).collect();
        self.detached_sessions.retain(|id| live_ids.contains(id));
        self.session_terminal_states
            .retain(|id, _| live_ids.contains(id));
        self.session_input_states
            .retain(|id, _| live_ids.contains(id));
        self.session_titles.retain(|id, _| live_ids.contains(id));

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
                TabId::Profiles => {}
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
                    if id >= 1 && id <= 9 {
                        self.dock.add_background_tab(TabId::ChildWindow(id));
                        self.set_toast(format!("Window {id}: {title}"));
                    }
                }
                EngineEvent::QuitRequested => {
                    self.quit_requested = true;
                }
                EngineEvent::ShowSmartClient => {
                    self.settings.show_sidebar = true;
                    self.sidebar.tab = SidebarTab::Inspector;
                    self.sidebar.inspector.tab = crate::panels::InspectorTab::SmartClient;
                }
            }
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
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

    /// Detach a session by ID into its own independent OS window.
    pub fn detach_session(&mut self, ses_id: u64) {
        self.detached_sessions.insert(ses_id);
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

    /// Open (or focus) the in-tab Profiles editor for `sel`.
    pub fn open_profiles_tab(&mut self, sel: ProfileSelection) {
        self.sidebar.profile_sel = sel;
        self.dock.open_or_focus(TabId::Profiles);
    }

    /// Render the complete WinTin26 UI inside `ui` (shared by `eframe::App::ui`
    /// and `egui_kittest::Harness`).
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

        // 1. Single Slim Top Row: `[| ]` sidebar toggle + detached window dock chips
        egui::Panel::top("wintin_top_bar")
            .frame(surface_frame(&self.palette, Margin::symmetric(8, 5)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if sidebar_toggle_button(ui, self.settings.show_sidebar, &self.palette)
                        .on_hover_text("Toggle Sidebar (Ctrl+B)")
                        .clicked()
                    {
                        self.settings.show_sidebar = !self.settings.show_sidebar;
                        self.save_settings_if_enabled();
                    }

                    let detached_list: Vec<(u64, String)> = self
                        .engine
                        .sessions
                        .iter()
                        .filter(|s| self.detached_sessions.contains(&s.id))
                        .map(|s| {
                            let title = self
                                .session_titles
                                .get(&s.id)
                                .cloned()
                                .unwrap_or_else(|| s.name.clone());
                            (s.id, title)
                        })
                        .collect();
                    for (ses_id, title) in detached_list {
                        if ui
                            .add(secondary_button(&format!("{title} [Win]"), &self.palette))
                            .on_hover_text("Click to dock back")
                            .clicked()
                        {
                            self.dock_session(ses_id);
                        }
                    }

                    if !self.dock.contains(&TabId::Profiles) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(secondary_button("Profiles", &self.palette))
                                .on_hover_text("Ctrl+K")
                                .clicked()
                            {
                                let sel = self.sidebar.profile_sel;
                                self.open_profiles_tab(sel);
                            }
                        });
                    }
                });
            });

        // 2. Bottom Panel: Compact Status Bar (no clock, uniform font size)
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

        // 3. Collapsible Left Sidebar (`Ctrl+B`): Profiles, Inspector, Session, Settings
        if self.settings.show_sidebar {
            let max_w = (ui.available_width() * 0.42).max(280.0);
            egui::Panel::left("wintin_sidebar")
                .resizable(true)
                .default_size(310.0)
                .min_size(260.0)
                .max_size(max_w)
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.panel_bg())
                        .stroke(Stroke::new(1.0, self.palette.border()))
                        .inner_margin(Margin::same(10)),
                )
                .show(ui, |ui| {
                    let actions = show_sidebar(
                        ui,
                        &mut self.engine,
                        &mut self.settings,
                        &mut self.sidebar,
                        &self.palette,
                    );
                    self.handle_sidebar_actions(&ctx, actions);
                });
        }

        // 4. Central Panel: Recursive Split-Pane Dock Workspace OR Welcome View
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if self.dock.is_empty() {
                    self.show_welcome_workspace(ui);
                } else {
                    let area = ui.available_rect_before_wrap();
                    let mut dock_root = std::mem::replace(
                        &mut self.dock.root,
                        DockNode::Leaf {
                            id: 0,
                            tabs: Vec::new(),
                            active: 0,
                        },
                    );
                    let mut pending_drop: Option<(u64, TabId, u64, DropZone)> = None;
                    let mut pending_close: Option<TabId> = None;
                    let mut pending_detach: Option<u64> = None;

                    self.render_dock_node(
                        ui,
                        &ctx,
                        &mut dock_root,
                        area,
                        &mut pending_drop,
                        &mut pending_close,
                        &mut pending_detach,
                    );
                    self.dock.root = dock_root;

                    if let Some((src, tab, dst, zone)) = pending_drop {
                        self.dock.drop_tab(src, tab, dst, zone);
                        self.dock.dragging_tab = None;
                    } else if !ui.input(|i| i.pointer.primary_down()) {
                        self.dock.dragging_tab = None;
                    }

                    if let Some(ses_id) = pending_detach {
                        self.detach_session(ses_id);
                    } else if let Some(tab) = pending_close {
                        self.close_tab(&tab);
                    }
                }
            });

        // 5. Detached Multi-Window Sessions (independent OS windows for Cubit UIA / dual-boxing)
        self.render_detached_windows(&ctx);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dock_node(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        node: &mut DockNode,
        rect: Rect,
        pending_drop: &mut Option<(u64, TabId, u64, DropZone)>,
        pending_close: &mut Option<TabId>,
        pending_detach: &mut Option<u64>,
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
                            pending_drop,
                            pending_close,
                            pending_detach,
                        );
                        handle_splitter(ui, *id, *dir, handle_r, ratio, w, &self.palette);
                        self.render_dock_node(
                            ui,
                            ctx,
                            second,
                            r2,
                            pending_drop,
                            pending_close,
                            pending_detach,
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
                            pending_drop,
                            pending_close,
                            pending_detach,
                        );
                        handle_splitter(ui, *id, *dir, handle_r, ratio, h, &self.palette);
                        self.render_dock_node(
                            ui,
                            ctx,
                            second,
                            r2,
                            pending_drop,
                            pending_close,
                            pending_detach,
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

                // Pane header (draggable tab bar)
                let header_h = 34.0f32;
                let header_rect = Rect::from_min_max(
                    rect.min,
                    Pos2::new(rect.max.x, (rect.min.y + header_h).min(rect.max.y)),
                );
                let body_rect = Rect::from_min_max(Pos2::new(rect.min.x, header_rect.max.y), rect.max);

                ui.painter()
                    .rect_filled(header_rect, 0.0, self.palette.surface_bg());
                ui.painter().line_segment(
                    [
                        Pos2::new(header_rect.min.x, header_rect.max.y),
                        Pos2::new(header_rect.max.x, header_rect.max.y),
                    ],
                    Stroke::new(1.0, self.palette.border()),
                );

                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(header_rect.shrink2(Vec2::new(6.0, 3.0))),
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            for (t_idx, tab) in tabs.iter().enumerate() {
                                let is_active = t_idx == *active;
                                let (label, dot, unread) = self.tab_display_info(tab);
                                let fill = if is_active {
                                    self.palette.elevated_bg()
                                } else {
                                    self.palette.panel_bg()
                                };
                                let stroke_col = if is_active {
                                    self.palette.muted_fg()
                                } else {
                                    self.palette.border()
                                };

                                let frame_resp = egui::Frame::new()
                                    .fill(fill)
                                    .stroke(Stroke::new(1.0, stroke_col))
                                    .corner_radius(CornerRadius::same(5))
                                    .inner_margin(Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal_centered(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            if let Some(col) = dot {
                                                let (r, _) = ui.allocate_exact_size(
                                                    Vec2::new(7.0, 7.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().circle_filled(r.center(), 3.5, col);
                                            }
                                            let txt = RichText::new(&label).color(if is_active {
                                                self.palette.terminal_fg()
                                            } else {
                                                self.palette.muted_fg()
                                            });
                                            let lbl_resp = ui.add(
                                                egui::Label::new(txt)
                                                    .sense(Sense::click_and_drag()),
                                            );
                                            if lbl_resp.clicked() {
                                                *active = t_idx;
                                                self.dock.focused_leaf = leaf_id;
                                                self.activate_tab_in_engine(tab);
                                            }
                                            if lbl_resp.drag_started() {
                                                self.dock.dragging_tab =
                                                    Some((leaf_id, tab.clone()));
                                            }
                                            if let TabId::Session(ses_id) = *tab {
                                                lbl_resp.context_menu(|ui| {
                                                    if ui.button("Pop Out to Window").clicked() {
                                                        *pending_detach = Some(ses_id);
                                                        ui.close();
                                                    }
                                                    if ui.button("Disconnect").clicked() {
                                                        *pending_close = Some(tab.clone());
                                                        ui.close();
                                                    }
                                                });
                                            }
                                            if unread > 0 && !is_active {
                                                chip(
                                                    ui,
                                                    &unread.to_string(),
                                                    self.palette.terminal_fg(),
                                                    &self.palette,
                                                );
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .color(self.palette.muted_fg()),
                                                    )
                                                    .frame(false),
                                                )
                                                .clicked()
                                            {
                                                *pending_close = Some(tab.clone());
                                            }
                                        });
                                    })
                                    .response;
                                let _ = frame_resp;
                            }
                        });
                    },
                );

                // Pane body
                let active_tab = tabs[*active].clone();
                if body_rect.height() > 16.0 && body_rect.width() > 16.0 {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                        ui.set_clip_rect(body_rect);
                        self.render_tab_body(ui, ctx, leaf_id, &active_tab);
                    });
                }

                // 5-way Drag Compass overlay when dragging a tab over this pane
                if let Some((src_leaf, drag_tab)) = self.dock.dragging_tab.clone() {
                    if let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
                        if body_rect.contains(pointer) {
                            let hovered_zone =
                                paint_five_way_compass(ui, body_rect, pointer, &self.palette);
                            if ui.input(|i| i.pointer.primary_released()) {
                                if let Some(zone) = hovered_zone {
                                    *pending_drop = Some((src_leaf, drag_tab, leaf_id, zone));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn render_tab_body(&mut self, ui: &mut Ui, ctx: &Context, leaf_id: u64, tab: &TabId) {
        match tab {
            TabId::Profiles => {
                egui::ScrollArea::vertical()
                    .id_salt(("profiles_tab_body", leaf_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let actions = show_profile_editor_tab(
                            ui,
                            &mut self.settings,
                            &mut self.sidebar,
                            &self.palette,
                        );
                        self.handle_sidebar_actions(ctx, actions);
                    });
            }
            TabId::Session(ses_id) => {
                let salt = format!("pane_{leaf_id}_ses_{ses_id}");
                self.render_session_body(ui, ctx, *ses_id, &salt);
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
                );
                self.last_visible_rows = visible_rows;
                expose_console_uia_node(ui, &self.engine.windows[wid].buffer, &salt);
                self.handle_terminal_actions(ctx, None, wid, term_actions);
            }
        }
    }

    /// Shared DRY renderer for a live session's terminal viewport, UIA nodes, and command bar
    /// (used identically by docked split panes and detached OS windows).
    fn render_session_body(&mut self, ui: &mut Ui, ctx: &Context, ses_id: u64, salt: &str) {
        let Some(ses_idx) = self.engine.find_session_by_id(ses_id) else {
            return;
        };
        self.engine.sessions[ses_idx].unread_lines = 0;
        let ses_name = self.engine.sessions[ses_idx].name.clone();
        let rect = ui.max_rect();
        let input_h = 44.0f32;
        let term_rect = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.max.x, (rect.max.y - input_h).max(rect.min.y)),
        );
        let input_rect = Rect::from_min_max(Pos2::new(rect.min.x, term_rect.max.y), rect.max);

        ui.scope_builder(egui::UiBuilder::new().max_rect(term_rect), |ui| {
            ui.set_clip_rect(term_rect);
            self.auto_fit_wrap_width(ui);
            let mut view_state = self
                .session_terminal_states
                .remove(&ses_id)
                .unwrap_or_default();
            let (term_actions, visible_rows) = show_terminal_viewport(
                ui,
                salt,
                &self.engine.sessions[ses_idx].buffer,
                &mut view_state,
                &self.palette,
                self.settings.font_size,
                self.settings.line_height_mult,
                self.settings.raw_ansi_mode,
            );
            self.session_terminal_states.insert(ses_id, view_state);
            self.last_visible_rows = visible_rows;
            expose_session_uia_nodes(ui, &self.engine, ses_idx, salt);
            self.handle_terminal_actions(ctx, Some(ses_idx), WIN_MAIN, term_actions);
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(input_rect), |ui| {
            let mut input_state = self
                .session_input_states
                .remove(&ses_id)
                .unwrap_or_default();
            let input_actions = show_input_bar(
                ui,
                &self.engine,
                Some(ses_idx),
                salt,
                &mut input_state,
                &self.palette,
                self.settings.font_size,
                false,
            );
            self.session_input_states.insert(ses_id, input_state);
            self.handle_input_actions(Some(&ses_name), Some(ses_id), input_actions);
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
            TabId::Profiles => ("Profiles".to_string(), None, 0),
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
            TabId::Profiles => {
                self.dock.remove_tab(tab);
            }
        }
    }

    fn show_welcome_workspace(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let input_h = 44.0f32;
        let welcome_rect = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.max.x, (rect.max.y - input_h).max(rect.min.y)),
        );
        let input_rect =
            Rect::from_min_max(Pos2::new(rect.min.x, welcome_rect.max.y), rect.max);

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

            if ui
                .add(primary_button("Open Profiles", &self.palette))
                .clicked()
            {
                let sel = self.sidebar.profile_sel;
                self.open_profiles_tab(sel);
            }

            ui.add_space(18.0);
            egui::Grid::new("welcome_hints_grid")
                .num_columns(2)
                .spacing([20.0, 7.0])
                .show(ui, |ui| {
                    let rows = [
                        ("Ctrl+B", "Toggle sidebar"),
                        ("Ctrl+K", "Open profiles tab"),
                        ("#ses name host port", "Connect from the input bar"),
                        ("Ctrl+D", "Open inspector"),
                        ("Drag tab", "Stack or 4-way split panes"),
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
                false,
            );
            self.input_state = input_state;
            self.handle_input_actions(None, None, input_actions);
        });
    }

    fn handle_sidebar_actions(&mut self, ctx: &Context, actions: Vec<SidebarAction>) {
        for act in actions {
            match act {
                SidebarAction::Launch(spec) => self.launch_spec(spec),
                SidebarAction::OpenProfilesTab(sel) => self.open_profiles_tab(sel),
                SidebarAction::RunCommand(cmd) => {
                    let active_name = self.focused_session_name();
                    self.engine
                        .submit_input_for_session(active_name.as_deref(), &cmd);
                    self.process_engine_events();
                }
                SidebarAction::SettingsChanged { reload_fonts } => {
                    self.palette = self.settings.effective_palette();
                    apply_settings_to_engine(&self.settings, &mut self.engine);
                    if reload_fonts {
                        configure_fonts(ctx, &self.settings.font_family);
                    }
                    self.save_settings_if_enabled();
                }
                SidebarAction::ReadScript => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("WinTin scripts", &["tin", "txt", "rc", "src"])
                        .pick_file()
                    {
                        let active_name = self.focused_session_name();
                        self.engine.submit_input_for_session(
                            active_name.as_deref(),
                            &format!("#read {{{}}}", path.display()),
                        );
                        self.process_engine_events();
                    }
                }
                SidebarAction::WriteDefinitions => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("WinTin scripts", &["tin", "txt"])
                        .set_file_name("wintin26.tin")
                        .save_file()
                    {
                        let active_name = self.focused_session_name();
                        self.engine.submit_input_for_session(
                            active_name.as_deref(),
                            &format!("#write {{{}}}", path.display()),
                        );
                        self.process_engine_events();
                    }
                }
                SidebarAction::ToggleLog => {
                    let is_logging = self
                        .engine
                        .active_session()
                        .is_some_and(|s| s.logfile.is_some());
                    let active_name = self.focused_session_name();
                    if is_logging {
                        self.engine
                            .submit_input_for_session(active_name.as_deref(), "#log");
                    } else if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Log files", &["log", "txt"])
                        .set_file_name("session.log")
                        .save_file()
                    {
                        self.engine.submit_input_for_session(
                            active_name.as_deref(),
                            &format!("#log {{{}}}", path.display()),
                        );
                    }
                    self.process_engine_events();
                }
                SidebarAction::DetachActiveSession => {
                    if let Some(TabId::Session(ses_id)) = self.dock.focused_tab() {
                        self.detach_session(ses_id);
                    }
                }
                SidebarAction::TestBell => {
                    self.sound.play_bell();
                    self.set_toast("Bell");
                }
                SidebarAction::BrowseMspDir => {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.settings.msp_dir = dir.to_string_lossy().to_string();
                        apply_settings_to_engine(&self.settings, &mut self.engine);
                        self.save_settings_if_enabled();
                    }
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
                egui::Panel::top(format!("{salt}_top"))
                    .frame(surface_frame(&self.palette, Margin::symmetric(10, 5)))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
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

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        self.render_session_body(ui, &vp_ctx, ses_id, &salt);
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

    fn focused_session_name(&self) -> Option<String> {
        let id = self.focused_session_id()?;
        let idx = self.engine.find_session_by_id(id)?;
        Some(self.engine.sessions[idx].name.clone())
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
        let mut toggle_inspector = false;
        let mut open_search = false;
        let mut copy_sel = false;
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
            if i.consume_key(Modifiers::COMMAND, Key::D) {
                toggle_inspector = true;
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
            if !any_text_focused && i.consume_key(Modifiers::COMMAND, Key::C) {
                copy_sel = true;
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
            let sel = self.sidebar.profile_sel;
            self.open_profiles_tab(sel);
        }
        if toggle_inspector {
            if self.settings.show_sidebar && self.sidebar.tab == SidebarTab::Inspector {
                self.settings.show_sidebar = false;
            } else {
                self.settings.show_sidebar = true;
                self.sidebar.tab = SidebarTab::Inspector;
            }
            self.save_settings_if_enabled();
        }
        if open_search {
            if let Some(id) = self.focused_session_id() {
                self.session_terminal_states
                    .entry(id)
                    .or_default()
                    .open_search();
            }
        }
        if copy_sel {
            if let Some(id) = self.focused_session_id() {
                if let Some(idx) = self.engine.find_session_by_id(id) {
                    if let Some(txt) = self
                        .session_terminal_states
                        .get(&id)
                        .and_then(|st| st.selected_text(&self.engine.sessions[idx].buffer))
                    {
                        ctx.copy_text(txt);
                        self.set_toast("Copied");
                    }
                }
            }
        }
        if select_all {
            if let Some(id) = self.focused_session_id() {
                if let Some(idx) = self.engine.find_session_by_id(id) {
                    let buf = self.engine.sessions[idx].buffer.clone();
                    self.session_terminal_states
                        .entry(id)
                        .or_default()
                        .select_all(&buf);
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

    fn show_status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let active_ses = self
                .focused_session_id()
                .and_then(|id| self.engine.find_session_by_id(id))
                .map(|idx| &self.engine.sessions[idx]);

            if let Some(ses) = active_ses {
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
                let line_count = self
                    .focused_session_id()
                    .and_then(|id| self.engine.find_session_by_id(id))
                    .map(|idx| self.engine.sessions[idx].buffer.len())
                    .unwrap_or(0);
                if line_count > 0 {
                    ui.label(
                        RichText::new(format!("{line_count} lines"))
                            .small()
                            .color(self.palette.muted_fg()),
                    );
                }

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
/// so AI agents (such as Cubit) can read game state and recent plain-text output directly.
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
