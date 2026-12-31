//! Main `WinTinApp` shell uniting `WinTinEngine`, live TCP sessions, menus,
//! multi-session / child-window tab bar, virtualized terminal viewport,
//! persistent command bar, collapsible Inspector drawer, modals, and status bar.

use crate::demo_mud::spawn_demo_mud_server;
use crate::dialogs::{show_active_modal, ActiveModal, DialogAction, ModalState, SettingsTab};
use crate::fonts::configure_fonts;
use crate::input_bar::{show_input_bar, InputBarAction, InputBarState};
use crate::panels::{show_inspector_drawer, InspectorAction, InspectorState, InspectorTab};
use crate::sound::SoundPlayer;
use crate::storage::AppSettings;
use crate::terminal_view::{show_terminal_viewport, TerminalAction, TerminalViewState};
use crate::theme::{ThemePalette, ThemePreset};
use egui::{
    Color32, Context, CornerRadius, Key, Margin, Modifiers, RichText, Stroke, Ui, Vec2,
};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wintin_core::msp::{resolve_safe_sound_path, MspAction};
use wintin_core::telnet::{net_channel, NetMessage, TcpTransport};
use wintin_core::{EngineEvent, WinTinEngine, WIN_DEBUG, WIN_INPUT, WIN_MAIN};

/// Top-level WinTin26 GUI application.
pub struct WinTinApp {
    pub engine: WinTinEngine,
    pub settings: AppSettings,
    pub palette: ThemePalette,
    pub sound: SoundPlayer,

    pub active_window_tab: usize,
    pub terminal_states: Vec<TerminalViewState>,
    pub input_state: InputBarState,
    pub inspector_state: InspectorState,
    pub modal_state: ModalState,

    pub persist_settings: bool,
    pub fixed_clock_override: Option<String>,
    pub quit_requested: bool,

    status_toast: Option<(String, Instant)>,
    last_visible_rows: usize,
    last_visuals_applied: Option<ThemePalette>,
    fonts_initialized: bool,

    // Live TCP session sockets & inbound event channel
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
            input_state: InputBarState::default(),
            inspector_state: InspectorState::default(),
            modal_state,
            persist_settings,
            fixed_clock_override: None,
            quit_requested: false,
            status_toast: None,
            last_visible_rows: 30,
            last_visuals_applied: None,
            fonts_initialized: false,
            transports: HashMap::new(),
            net_tx,
            net_rx,
            egui_ctx,
        }
    }

    /// Apply current fonts & theme visuals if not yet applied or changed.
    fn sync_visuals(&mut self, ctx: &Context) {
        if !self.fonts_initialized {
            configure_fonts(ctx, &self.settings.font_family);
            self.fonts_initialized = true;
        }
        if self.last_visuals_applied.as_ref() != Some(&self.palette) {
            ctx.set_visuals(self.palette.to_egui_visuals());
            self.last_visuals_applied = Some(self.palette.clone());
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
                    self.set_toast(format!("Connected to session '{session_name}'"));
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
                            self.set_toast(format!("Connected to {host}:{port}"));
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
                EngineEvent::Bell => {
                    self.sound.play_bell();
                }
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
                            self.engine.tintin_debug(
                                &format!("#MSP sound file not found safely in sound dir: {requested}"),
                                None,
                            );
                        }
                    }
                    MspAction::DebugEcho(_) => {}
                },
                EngineEvent::PanelText { .. } => {}
                EngineEvent::SplitModeChanged(on) => {
                    self.set_toast(if on {
                        "Split input view enabled"
                    } else {
                        "Split input view disabled"
                    });
                }
                EngineEvent::WindowOpened { id, title } => {
                    if id != WIN_MAIN && id != WIN_INPUT && id != WIN_DEBUG {
                        self.set_toast(format!("Window {id} opened: {title}"));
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

    pub fn launch_demo_mud(&mut self) {
        match spawn_demo_mud_server() {
            Ok(port) => {
                let name = if self.engine.find_session_index("demo").is_none() {
                    "demo".to_string()
                } else {
                    let n = self.modal_state.next_session_num;
                    self.modal_state.next_session_num += 1;
                    format!("demo{n}")
                };
                if let Err(err) = self.engine.create_session(&name, "127.0.0.1", port) {
                    self.engine.tintin_puts(&err, None);
                }
                self.active_window_tab = WIN_MAIN;
                self.process_engine_events();
            }
            Err(err) => {
                self.engine
                    .tintin_puts(&format!("#Failed to start demo MUD: {err}"), None);
            }
        }
    }

    /// Render the complete WinTin26 UI inside `ui` (shared by `eframe::App::ui`
    /// AND `egui_kittest::Harness`).
    pub fn render_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.sync_visuals(&ctx);
        self.poll_background();
        self.handle_global_shortcuts(&ctx);

        // Expire status toasts cleanly after 4 seconds.
        if let Some((_, ts)) = &self.status_toast {
            if ts.elapsed() > Duration::from_secs(4) {
                self.status_toast = None;
            }
        }

        // 1. Top Panel: Menu Bar + Session/Window Tab Strip
        egui::Panel::top("wintin_top_bar")
            .frame(
                egui::Frame::new()
                    .fill(self.palette.surface_bg())
                    .stroke(Stroke::new(1.0, self.palette.border()))
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                self.show_menu_bar(ui);
                ui.add_space(3.0);
                self.show_tab_strip(ui);
            });

        // 2. Bottom Panel (very bottom): Status Bar
        egui::Panel::bottom("wintin_status_bar")
            .frame(
                egui::Frame::new()
                    .fill(self.palette.panel_bg())
                    .stroke(Stroke::new(1.0, self.palette.border()))
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ui, |ui| {
                self.show_status_bar(ui);
            });

        // 3. Bottom Panel (above status bar): Persistent Command Input Bar
        let modal_open = self.modal_state.active.is_some();
        egui::Panel::bottom("wintin_input_bar")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let input_actions = show_input_bar(
                    ui,
                    &self.engine,
                    &mut self.input_state,
                    &self.palette,
                    self.settings.font_size,
                    modal_open,
                );
                for act in input_actions {
                    match act {
                        InputBarAction::SubmitLines(lines) => {
                            for line in lines {
                                self.engine.submit_input(&line);
                                self.process_engine_events();
                            }
                            if let Some(st) = self.terminal_states.get_mut(self.active_window_tab) {
                                st.jump_to_bottom();
                            }
                        }
                        InputBarAction::TriggerMacro(vk) => {
                            self.engine.trigger_key_macro(&vk);
                            self.process_engine_events();
                        }
                        InputBarAction::PageScrollUp => {
                            let total = self.engine.windows[self.active_window_tab].buffer.len();
                            self.terminal_states[self.active_window_tab].page_scroll(
                                true,
                                self.last_visible_rows,
                                total,
                            );
                        }
                        InputBarAction::PageScrollDown => {
                            let total = self.engine.windows[self.active_window_tab].buffer.len();
                            self.terminal_states[self.active_window_tab].page_scroll(
                                false,
                                self.last_visible_rows,
                                total,
                            );
                        }
                    }
                }
            });

        // Optional Split Input Log strip when `#split` is active!
        if self.engine.splitting {
            egui::Panel::bottom("wintin_split_input_log")
                .resizable(true)
                .default_size(78.0)
                .min_size(48.0)
                .max_size(200.0)
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.terminal_bg())
                        .stroke(Stroke::new(1.0, self.palette.accent().gamma_multiply(0.5)))
                        .inner_margin(Margin::symmetric(10, 4)),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("SPLIT INPUT WINDOW")
                                .size(10.5)
                                .strong()
                                .color(self.palette.accent()),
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
                                            .size((self.settings.font_size - 1.5).max(11.0))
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
                                self.engine.submit_input(&cmd);
                                self.process_engine_events();
                            }
                            InspectorAction::CloseDrawer => {
                                self.settings.show_inspector = false;
                                self.save_settings_if_enabled();
                                self.input_state.request_focus = true;
                            }
                        }
                    }
                });
        }

        // 5. Central Panel: High-Performance Virtualized Terminal Viewport
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                // Auto-fit wrap column to viewport width if enabled in Settings.
                if self.settings.auto_wrap_viewport {
                    let mono = egui::FontId::monospace(self.settings.font_size);
                    let cw = ui.fonts_mut(|f| f.glyph_width(&mono, 'W').max(7.0));
                    let cols = (((ui.available_width() - 28.0) / cw).floor() as usize).clamp(40, 240);
                    if self.engine.config.wrap_length != cols {
                        self.engine.config.set_wrap_length(cols);
                    }
                }

                let win_id = self.active_window_tab.min(self.engine.windows.len() - 1);
                let (term_actions, visible_rows) = show_terminal_viewport(
                    ui,
                    &format!("term_win_{win_id}"),
                    &self.engine.windows[win_id].buffer,
                    &mut self.terminal_states[win_id],
                    &self.palette,
                    self.settings.font_size,
                    self.settings.line_height_mult,
                    self.settings.raw_ansi_mode,
                );
                self.last_visible_rows = visible_rows;

                for act in term_actions {
                    match act {
                        TerminalAction::CopyText(txt) => {
                            ctx.copy_text(txt);
                            self.set_toast("Selection copied to clipboard");
                        }
                        TerminalAction::SaveSelectionToFile(txt) => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Text files", &["txt", "log"])
                                .set_file_name("selection.txt")
                                .save_file()
                            {
                                if std::fs::write(&path, txt).is_ok() {
                                    self.set_toast(format!("Saved selection to {}", path.display()));
                                }
                            }
                        }
                        TerminalAction::ClearBuffer => {
                            self.engine.windows[win_id].buffer.clear();
                            self.set_toast("Output buffer cleared");
                        }
                        TerminalAction::FocusInput => {
                            if !modal_open {
                                self.input_state.request_focus = true;
                            }
                        }
                        TerminalAction::OpenUrl(url) => {
                            ctx.copy_text(url.clone());
                            self.set_toast(format!("Copied URL: {url}"));
                        }
                    }
                }
            });

        // 6. Active Modal Dialog (if any)
        let dialog_actions =
            show_active_modal(&ctx, &mut self.modal_state, &mut self.settings, &self.palette);
        for act in dialog_actions {
            match act {
                DialogAction::Connect { name, host, port } => {
                    let unique_name = self.unique_session_name(&name);
                    if let Err(err) = self.engine.create_session(&unique_name, &host, port) {
                        self.engine.tintin_puts(&err, None);
                    }
                    self.active_window_tab = WIN_MAIN;
                    self.process_engine_events();
                    self.input_state.request_focus = true;
                }
                DialogAction::LaunchDemoMud => {
                    self.launch_demo_mud();
                    self.input_state.request_focus = true;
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
                    self.set_toast("Played bell");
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
        let search_open = self.terminal_states[self.active_window_tab].search_open;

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
            if !modal_open && search_open && !any_text_focused && i.consume_key(Modifiers::NONE, Key::Escape) {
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
            let pointer_clicking = i.pointer.any_pressed() || i.pointer.any_click() || i.pointer.any_released();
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
            self.terminal_states[self.active_window_tab].open_search();
        }
        if close_search {
            self.terminal_states[self.active_window_tab].close_search();
        }
        if copy_sel {
            if let Some(txt) = self.terminal_states[self.active_window_tab]
                .selected_text(&self.engine.windows[self.active_window_tab].buffer)
            {
                ctx.copy_text(txt);
                self.set_toast("Selection copied to clipboard");
            }
        }
        if select_all {
            let win = self.active_window_tab;
            self.terminal_states[win].select_all(&self.engine.windows[win].buffer);
        }
        if !typed_unfocused.is_empty() {
            self.input_state.text.push_str(&typed_unfocused);
            self.input_state.request_focus = true;
            self.input_state.move_cursor_to_end = true;
        }
        if zoom_delta != 0.0 {
            self.settings.font_size = (self.settings.font_size + zoom_delta).clamp(10.0, 26.0);
            self.save_settings_if_enabled();
        } else if zoom_reset {
            self.settings.font_size = 14.5;
            self.save_settings_if_enabled();
        }
    }

    fn show_menu_bar(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Connect...   Ctrl+K").clicked() {
                    self.modal_state.open_connect(&self.settings);
                    ui.close();
                }
                if ui.button("Launch Local Demo MUD").clicked() {
                    self.launch_demo_mud();
                    ui.close();
                }
                ui.separator();
                if ui.button("Load Command File (#read)...").clicked() {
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
                if ui.button("Save Definitions (#write)...").clicked() {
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
                    "Stop Session Log (#log)"
                } else {
                    "Start Session Log (#log)..."
                };
                if ui
                    .add_enabled(self.engine.active_session.is_some(), egui::Button::new(log_label))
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
                let win = self.active_window_tab;
                let has_sel = self.terminal_states[win].has_selection();
                if ui
                    .add_enabled(has_sel, egui::Button::new("Copy   Ctrl+C"))
                    .clicked()
                {
                    if let Some(txt) = self.terminal_states[win]
                        .selected_text(&self.engine.windows[win].buffer)
                    {
                        ui.ctx().copy_text(txt);
                        self.set_toast("Selection copied to clipboard");
                    }
                    ui.close();
                }
                if ui.button("Select All").clicked() {
                    self.terminal_states[win].select_all(&self.engine.windows[win].buffer);
                    ui.close();
                }
                if ui
                    .add_enabled(has_sel, egui::Button::new("Save Selection to File..."))
                    .clicked()
                {
                    if let Some(txt) = self.terminal_states[win]
                        .selected_text(&self.engine.windows[win].buffer)
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Text files", &["txt"])
                            .set_file_name("selection.txt")
                            .save_file()
                        {
                            let _ = std::fs::write(path, txt);
                        }
                    }
                    ui.close();
                }
                ui.separator();
                if ui.button("Find in Output   Ctrl+F").clicked() {
                    self.terminal_states[win].open_search();
                    ui.close();
                }
                if ui.button("Clear Output Buffer").clicked() {
                    self.engine.windows[win].buffer.clear();
                    self.terminal_states[win].clear_selection();
                    ui.close();
                }
                ui.separator();
                if ui.button("Definitions...   Ctrl+D").clicked() {
                    self.settings.show_inspector = true;
                    self.inspector_state.tab = InspectorTab::Definitions;
                    ui.close();
                }
                if ui.button("MUD Sound Protocol (MSP)...").clicked() {
                    self.modal_state.active = Some(ActiveModal::MspOptions);
                    ui.close();
                }
            });

            ui.menu_button("View", |ui| {
                ui.menu_button("Theme", |ui| {
                    for &preset in ThemePreset::ALL {
                        if ui
                            .selectable_label(self.settings.theme == preset, preset.display_name())
                            .clicked()
                        {
                            self.settings.theme = preset;
                            self.settings.custom_fg = None;
                            self.settings.custom_bg = None;
                            self.settings.custom_ansi_normal = None;
                            self.settings.custom_ansi_bright = None;
                            self.palette = self.settings.effective_palette();
                            self.save_settings_if_enabled();
                            ui.close();
                        }
                    }
                });
                if ui.button("Appearance, Colors & Fonts...").clicked() {
                    self.modal_state.settings_tab = SettingsTab::ThemeAndColors;
                    self.modal_state.active = Some(ActiveModal::Settings);
                    ui.close();
                }
                if ui.button("Text Wrap & Scrollback...").clicked() {
                    self.modal_state.settings_tab = SettingsTab::TypographyAndWrap;
                    self.modal_state.active = Some(ActiveModal::Settings);
                    ui.close();
                }
                ui.separator();
                if ui
                    .checkbox(&mut self.settings.show_inspector, "Inspector Drawer   Ctrl+D")
                    .changed()
                {
                    self.save_settings_if_enabled();
                }
                if ui.button("Smart Client (BPP)").clicked() {
                    self.settings.show_inspector = true;
                    self.inspector_state.tab = InspectorTab::SmartClient;
                    ui.close();
                }
                if ui.button("Debug & Mapper Log").clicked() {
                    self.settings.show_inspector = true;
                    self.inspector_state.tab = InspectorTab::DebugAndMap;
                    ui.close();
                }
                if ui
                    .checkbox(&mut self.settings.raw_ansi_mode, "Raw ANSI Escape View")
                    .changed()
                {
                    self.save_settings_if_enabled();
                }
            });

            ui.menu_button("Session", |ui| {
                let mut sw = self.engine.config.speedwalk;
                if ui.checkbox(&mut sw, "Speedwalk (#speedwalk)").changed() {
                    self.engine.submit_input("#speedwalk");
                    self.process_engine_events();
                }
                let mut ec = self.engine.config.echo;
                if ui.checkbox(&mut ec, "Echo Debug (#echo)").changed() {
                    self.engine.submit_input("#echo");
                    self.process_engine_events();
                }
                let mut ps = self.engine.config.presub;
                if ui.checkbox(&mut ps, "Pre-Sub Actions (#presub)").changed() {
                    self.engine.submit_input("#presub");
                    self.process_engine_events();
                }
                let mut ts = self.engine.config.togglesubs;
                if ui.checkbox(&mut ts, "Ignore Substitutes (#togglesubs)").changed() {
                    self.engine.submit_input("#togglesubs");
                    self.process_engine_events();
                }
                let mut vb = self.engine.config.verbatim;
                if ui.checkbox(&mut vb, "Verbatim Mode (#verbatim)").changed() {
                    self.engine.submit_input("#verbatim");
                    self.process_engine_events();
                }
                let mut sp = self.engine.splitting;
                if ui.checkbox(&mut sp, "Split Input Window (#split)").changed() {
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
                    if ui.checkbox(&mut ign, "Ignore Actions (#ignore)").changed() {
                        self.engine.submit_input("#ignore");
                        self.process_engine_events();
                    }
                    if ui.checkbox(&mut tick, "Ticker Active (#tickon)").changed() {
                        let cmd = if tick { "#tickon" } else { "#tickoff" };
                        self.engine.submit_input(cmd);
                        self.process_engine_events();
                    }
                    ui.separator();
                    if ui.button("Disconnect Active Session (#zap)").clicked() {
                        self.engine.submit_input("#zap");
                        self.process_engine_events();
                        ui.close();
                    }
                }
            });

            ui.menu_button("Help", |ui| {
                if ui.button("WinTin Command Reference (#help)").clicked() {
                    self.engine.submit_input("#help");
                    self.process_engine_events();
                    ui.close();
                }
                if ui.button("Keyboard Shortcuts...").clicked() {
                    self.modal_state.active = Some(ActiveModal::Shortcuts);
                    ui.close();
                }
                ui.separator();
                if ui.button("About WinTin26...").clicked() {
                    self.modal_state.active = Some(ActiveModal::About);
                    ui.close();
                }
            });
        });
    }

    fn show_tab_strip(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // 1. Main / Session tabs
            if self.engine.sessions.is_empty() {
                let active = self.active_window_tab == WIN_MAIN;
                self.tab_pill(
                    ui,
                    active,
                    Some(self.palette.muted_fg()),
                    "Main Console",
                    0,
                    false,
                    |app| app.active_window_tab = WIN_MAIN,
                    |_| {},
                );
            } else {
                let session_summaries: Vec<(usize, String, String, bool, usize)> = self
                    .engine
                    .sessions
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        (
                            i,
                            s.name.clone(),
                            format!("{}:{}", s.host, s.port),
                            self.engine.active_session == Some(i) && self.active_window_tab == WIN_MAIN,
                            s.unread_lines,
                        )
                    })
                    .collect();

                for (_idx, name, addr, is_active, unread) in session_summaries {
                    let close_name = name.clone();
                    let click_name = name.clone();
                    self.tab_pill(
                        ui,
                        is_active,
                        Some(self.palette.success()),
                        &format!("{name} ({addr})"),
                        unread,
                        true,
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

            // 2. Open Child Output Windows (`1..=9` from `#openwin` / `#highlight 5X..6X`)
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
                    Some(self.palette.accent()),
                    &format!("#{win_id} {title}"),
                    unread,
                    true,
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

            // Quick "+ Connect" button
            let add_btn = egui::Button::new(
                RichText::new("+ Connect")
                    .size(12.0)
                    .color(self.palette.accent()),
            )
            .fill(self.palette.elevated_bg())
            .stroke(Stroke::new(1.0, self.palette.border()))
            .corner_radius(CornerRadius::same(6));
            if ui.add(add_btn).on_hover_text("Connect to a MUD (Ctrl+K)").clicked() {
                self.modal_state.open_connect(&self.settings);
            }

            // Right-aligned uniform quick tool buttons
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let settings_open = self.modal_state.active == Some(ActiveModal::Settings);
                let pill_btn = |label: &str, active: bool, pal: &ThemePalette| {
                    egui::Button::new(
                        RichText::new(label).size(12.0).color(if active {
                            Color32::WHITE
                        } else {
                            pal.terminal_fg()
                        }),
                    )
                    .fill(if active {
                        pal.accent()
                    } else {
                        pal.elevated_bg()
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if active { pal.accent() } else { pal.border() },
                    ))
                    .corner_radius(CornerRadius::same(6))
                };

                if ui
                    .add(pill_btn("Settings", settings_open, &self.palette))
                    .on_hover_text("Appearance, Fonts & Wrap Length")
                    .clicked()
                {
                    self.modal_state.active = Some(ActiveModal::Settings);
                }
                let insp_active = self.settings.show_inspector;
                if ui
                    .add(pill_btn("Inspector", insp_active, &self.palette))
                    .on_hover_text("Definitions, BPP Smart Client, Debug & Path (Ctrl+D)")
                    .clicked()
                {
                    self.settings.show_inspector = !self.settings.show_inspector;
                    self.save_settings_if_enabled();
                }
                let find_open = self.terminal_states[self.active_window_tab].search_open;
                if ui
                    .add(pill_btn("Find", find_open, &self.palette))
                    .on_hover_text("Find in scrollback (Ctrl+F)")
                    .clicked()
                {
                    if find_open {
                        self.terminal_states[self.active_window_tab].close_search();
                    } else {
                        self.terminal_states[self.active_window_tab].open_search();
                    }
                }
            });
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
        on_click: F,
        on_close: C,
    ) where
        F: FnOnce(&mut Self),
        C: FnOnce(&mut Self),
    {
        let fill = if active {
            self.palette.terminal_bg()
        } else {
            self.palette.panel_bg()
        };
        let stroke_col = if active {
            self.palette.accent()
        } else {
            self.palette.border()
        };

        let mut clicked = false;
        let mut closed = false;

        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke_col))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if let Some(col) = dot_color {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.5, col);
                    }
                    let txt = RichText::new(label).size(12.0).color(if active {
                        self.palette.terminal_fg()
                    } else {
                        self.palette.muted_fg()
                    });
                    if ui.add(egui::Label::new(txt).sense(egui::Sense::click())).clicked() {
                        clicked = true;
                    }
                    if unread > 0 && !active {
                        egui::Frame::new()
                            .fill(self.palette.accent())
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(5, 0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(unread.to_string())
                                        .size(10.0)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                            });
                    }
                    if closable
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(12.0).color(self.palette.muted_fg()),
                                )
                                .frame(false),
                            )
                            .clicked()
                    {
                        closed = true;
                    }
                });
            });

        if closed {
            on_close(self);
        } else if clicked {
            on_click(self);
        }
    }

    fn show_status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Left: connection indicator & active mode badges
            if let Some(ses) = self.engine.active_session() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 4.0, self.palette.success());
                ui.label(
                    RichText::new(format!("{} ({}:{})", ses.name, ses.host, ses.port))
                        .small()
                        .strong()
                        .color(self.palette.terminal_fg()),
                );
            } else {
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 4.0, self.palette.muted_fg());
                ui.label(
                    RichText::new("Offline: press Ctrl+K to connect or launch Demo MUD")
                        .small()
                        .color(self.palette.muted_fg()),
                );
            }

            // Compact mode chips
            if self.engine.config.speedwalk {
                status_chip(ui, "SW", self.palette.accent(), &self.palette);
            }
            if self.engine.config.verbatim {
                status_chip(ui, "VERB", self.palette.warning(), &self.palette);
            }
            if self.engine.active_session().is_some_and(|s| s.logfile.is_some()) {
                status_chip(ui, "LOG", self.palette.success(), &self.palette);
            }
            if self.engine.active_session().is_some_and(|s| s.ignore) {
                status_chip(ui, "IGN", self.palette.danger(), &self.palette);
            }
            status_chip(
                ui,
                &format!("WRAP {}", self.engine.config.wrap_length),
                self.palette.muted_fg(),
                &self.palette,
            );

            if let Some((toast, _)) = &self.status_toast {
                ui.separator();
                ui.label(RichText::new(toast).small().color(self.palette.accent()));
            }

            // Right side: Clock, line count, live Tick countdown, and `#panel 1` / `#panel 2`!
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
                let line_count = self.engine.windows[self.active_window_tab].buffer.len();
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
                        self.palette.success()
                    };
                    status_chip(ui, &format!("TICK {secs:02}s"), col, &self.palette);
                }

                // Custom `#panel 2` and `#panel 1`
                for idx in [1usize, 0usize] {
                    if !self.engine.panels[idx].is_empty() {
                        ui.separator();
                        status_chip(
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
            // Keep ticker and clock fresh at ~0% idle CPU.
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

fn apply_settings_to_engine(settings: &AppSettings, engine: &mut WinTinEngine) {
    engine.config.set_wrap_length(settings.wrap_length);
    engine.config.msp_active = settings.msp_active;
    engine.config.msp_require_newline = settings.msp_require_newline;
    engine.config.msp_echo = settings.msp_echo;
    engine.config.msp_dir = settings.msp_dir.clone();
    for win in &mut engine.windows {
        win.buffer.set_max_lines(settings.max_scrollback_lines);
    }
}

fn status_chip(ui: &mut Ui, text: &str, color: Color32, palette: &ThemePalette) {
    egui::Frame::new()
        .fill(palette.elevated_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).monospace().color(color));
        });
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
