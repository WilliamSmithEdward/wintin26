//! Unified matte Charcoal modal dialogs:
//! - Connect & Inheritable Profiles (MUD base config -> Character overrides)
//! - Settings (Display & Colors)
//! - MSP Options
//! - Shortcuts & About

use crate::fonts::FONT_CHOICES;
use crate::storage::{AppSettings, CharacterProfile, LaunchSpec, MudProfile, ScriptLayer};
use crate::theme::{card_frame, modal_window, primary_button, secondary_button, ThemePalette};
use egui::{Color32, Context, RichText, ScrollArea, Vec2};

/// Active modal dialog (only one open at a time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModal {
    Connect,
    Settings,
    MspOptions,
    Shortcuts,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectTab {
    #[default]
    QuickConnect,
    Profiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Display,
    Colors,
}

/// What item is selected inside the Profiles editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSelection {
    Global,
    Mud(usize),
    Character(usize, usize),
}

/// Editable draft state for modals.
#[derive(Debug, Clone)]
pub struct ModalState {
    pub active: Option<ActiveModal>,
    pub connect_tab: ConnectTab,
    pub connect_name: String,
    pub connect_host: String,
    pub connect_port: String,
    pub connect_error: Option<String>,
    pub connect_focus_host: bool,
    pub connect_open_in_window: bool,

    pub profile_sel: Option<ProfileSelection>,
    pub settings_tab: SettingsTab,
    pub next_session_num: usize,
}

impl Default for ModalState {
    fn default() -> Self {
        Self {
            active: None,
            connect_tab: ConnectTab::QuickConnect,
            connect_name: String::new(),
            connect_host: String::new(),
            connect_port: String::new(),
            connect_error: None,
            connect_focus_host: false,
            connect_open_in_window: false,
            profile_sel: None,
            settings_tab: SettingsTab::Display,
            next_session_num: 1,
        }
    }
}

impl ModalState {
    pub fn open_connect(&mut self, settings: &AppSettings) {
        self.connect_name.clear();
        self.connect_host = settings.last_host.clone();
        self.connect_port = settings
            .last_port
            .filter(|&p| p > 0)
            .map(|p| p.to_string())
            .unwrap_or_default();
        self.connect_error = None;
        self.connect_focus_host = true;
        self.connect_tab = ConnectTab::QuickConnect;
        if self.profile_sel.is_none() {
            self.profile_sel = Some(if settings.profiles.is_empty() {
                ProfileSelection::Global
            } else {
                ProfileSelection::Mud(0)
            });
        }
        self.active = Some(ActiveModal::Connect);
    }

    pub fn open_profiles(&mut self, settings: &AppSettings) {
        self.open_connect(settings);
        self.connect_tab = ConnectTab::Profiles;
        self.connect_focus_host = false;
    }

    pub fn close(&mut self) {
        self.active = None;
        self.connect_error = None;
        self.connect_focus_host = false;
    }
}

/// Actions emitted from dialogs to `WinTinApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogAction {
    Launch(LaunchSpec),
    LaunchDemoMud,
    SettingsChanged { reload_fonts: bool },
    TestBell,
    BrowseMspDir,
}

/// Show whichever modal dialog is currently active.
pub fn show_active_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
) -> Vec<DialogAction> {
    let mut actions = Vec::new();
    let Some(kind) = modal.active else {
        return actions;
    };

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        modal.close();
        return actions;
    }

    // Dimmed full-viewport backdrop blocks clicks and focus from leaking behind modals.
    let screen_rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("wintin_modal_backdrop"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(145));
        });

    match kind {
        ActiveModal::Connect => show_connect_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::Settings => show_settings_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::MspOptions => show_msp_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::Shortcuts => show_shortcuts_modal(ctx, modal, palette),
        ActiveModal::About => show_about_modal(ctx, modal, palette),
    }

    actions
}

/// Split `host:port` or `host port` typed/pasted into the Host field.
pub fn parse_connect_host_port(raw_host: &str, raw_port: &str) -> (String, String) {
    let host_trimmed = raw_host.trim();
    let port_trimmed = raw_port.trim();

    if let Some((h, p)) = host_trimmed.rsplit_once(':') {
        if !h.is_empty() && !h.contains(':') && p.parse::<u16>().is_ok() {
            return (h.trim().to_string(), p.trim().to_string());
        }
    }

    let mut ws = host_trimmed.split_whitespace();
    if let (Some(h), Some(p), None) = (ws.next(), ws.next(), ws.next()) {
        if p.parse::<u16>().is_ok() {
            return (h.to_string(), p.to_string());
        }
    }

    (host_trimmed.to_string(), port_trimmed.to_string())
}

/// Derive a clean default session name when the optional Name field is left empty.
pub fn derive_default_session_name(raw_name: &str, host: &str, next_session_num: usize) -> String {
    let trimmed = raw_name.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }

    let host_clean = host.trim().trim_matches(|c| c == '[' || c == ']');
    let parts: Vec<&str> = host_clean.split('.').filter(|s| !s.is_empty()).collect();
    let is_ipv4 = parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok());

    if !is_ipv4 && !parts.is_empty() {
        let candidate = if parts.len() >= 3
            && matches!(
                parts[0].to_ascii_lowercase().as_str(),
                "www" | "play" | "mud" | "game" | "connect"
            ) {
            parts[1]
        } else {
            parts[0]
        };
        let sanitized: String = candidate
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(24)
            .collect();
        if !sanitized.is_empty() {
            return sanitized;
        }
    }

    format!("ses{next_session_num}")
}

fn show_connect_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut open = true;
    let size = if modal.connect_tab == ConnectTab::Profiles {
        Vec2::new(660.0, 440.0)
    } else {
        Vec2::new(500.0, 430.0)
    };

    modal_window("Connect", &mut open, size).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(modal.connect_tab == ConnectTab::QuickConnect, "Quick Connect")
                .clicked()
            {
                modal.connect_tab = ConnectTab::QuickConnect;
                modal.connect_focus_host = true;
            }
            if ui
                .selectable_label(modal.connect_tab == ConnectTab::Profiles, "Profiles & Characters")
                .clicked()
            {
                modal.connect_tab = ConnectTab::Profiles;
                if modal.profile_sel.is_none() && !settings.profiles.is_empty() {
                    modal.profile_sel = Some(ProfileSelection::Mud(0));
                }
            }
        });
        ui.separator();
        ui.add_space(4.0);

        match modal.connect_tab {
            ConnectTab::QuickConnect => {
                show_quick_connect_tab(ctx, ui, modal, settings, palette, actions);
            }
            ConnectTab::Profiles => {
                show_profiles_editor_tab(ui, modal, settings, palette, actions);
            }
        }
    });

    if !open {
        modal.close();
    }
}

fn show_quick_connect_tab(
    ctx: &Context,
    ui: &mut egui::Ui,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let host_id = egui::Id::unique("connect_mud_host");
    let port_id = egui::Id::unique("connect_mud_port");
    let name_id = egui::Id::unique("connect_session_name");
    let mut submit_connect = false;

    egui::Grid::new("connect_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            let lbl_host = ui.label("Host");
            let host_resp = ui
                .add(
                    egui::TextEdit::singleline(&mut modal.connect_host)
                        .id(host_id)
                        .desired_width(340.0)
                        .hint_text("host or host:port"),
                )
                .labelled_by(lbl_host.id);

            if modal.connect_focus_host {
                host_resp.request_focus();
                if !modal.connect_host.is_empty() {
                    let len = modal.connect_host.chars().count();
                    if let Some(mut edit_state) = egui::TextEdit::load_state(ctx, host_id) {
                        edit_state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(len),
                            ),
                        ));
                        edit_state.store(ctx, host_id);
                    }
                }
                modal.connect_focus_host = false;
            }
            if host_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit_connect = true;
            }
            ui.end_row();

            let lbl_port = ui.label("Port");
            let port_resp = ui
                .add(
                    egui::TextEdit::singleline(&mut modal.connect_port)
                        .id(port_id)
                        .desired_width(110.0)
                        .hint_text("4000"),
                )
                .labelled_by(lbl_port.id);
            if port_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit_connect = true;
            }
            ui.end_row();

            let lbl_name = ui.label("Name");
            let name_resp = ui
                .add(
                    egui::TextEdit::singleline(&mut modal.connect_name)
                        .id(name_id)
                        .desired_width(340.0)
                        .hint_text("optional"),
                )
                .labelled_by(lbl_name.id);
            if name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit_connect = true;
            }
            ui.end_row();
        });

    ui.add_space(4.0);
    ui.checkbox(&mut modal.connect_open_in_window, "Open in new window");

    if let Some(err) = &modal.connect_error {
        ui.add_space(4.0);
        ui.label(RichText::new(err).small().color(palette.danger()));
    }

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.add(primary_button("Connect", palette)).clicked() {
            submit_connect = true;
        }
        if ui.add(secondary_button("Save Profile", palette)).clicked() {
            let (host, port_str) =
                parse_connect_host_port(&modal.connect_host, &modal.connect_port);
            if host.is_empty() {
                modal.connect_error = Some("Host is required.".to_string());
            } else if let Some(port) = port_str.parse::<u16>().ok().filter(|&p| p > 0) {
                let name = derive_default_session_name(
                    &modal.connect_name,
                    &host,
                    modal.next_session_num,
                );
                modal.connect_host = host.clone();
                modal.connect_port = port.to_string();
                modal.connect_error = None;
                if let Some(existing) = settings.profiles.iter_mut().find(|p| p.name == name) {
                    existing.host = host;
                    existing.port = port;
                } else {
                    settings.profiles.push(MudProfile {
                        name,
                        host,
                        port,
                        layer: ScriptLayer::default(),
                        characters: Vec::new(),
                    });
                }
                let idx = settings.profiles.len().saturating_sub(1);
                modal.profile_sel = Some(ProfileSelection::Mud(idx));
                actions.push(DialogAction::SettingsChanged {
                    reload_fonts: false,
                });
            } else {
                modal.connect_error = Some("Port must be 1-65535.".to_string());
            }
        }
        let has_any = !modal.connect_host.is_empty()
            || !modal.connect_port.is_empty()
            || !modal.connect_name.is_empty();
        if ui
            .add_enabled(has_any, secondary_button("Clear", palette))
            .clicked()
        {
            modal.connect_host.clear();
            modal.connect_port.clear();
            modal.connect_name.clear();
            modal.connect_error = None;
            modal.connect_focus_host = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(secondary_button("Demo MUD", palette)).clicked() {
                actions.push(DialogAction::LaunchDemoMud);
                modal.close();
            }
        });
    });

    if submit_connect {
        let (host, port_str) = parse_connect_host_port(&modal.connect_host, &modal.connect_port);
        if host.is_empty() {
            modal.connect_error = Some("Host is required.".to_string());
        } else if let Some(port) = port_str.parse::<u16>().ok().filter(|&p| p > 0) {
            let name =
                derive_default_session_name(&modal.connect_name, &host, modal.next_session_num);
            settings.last_host = host.clone();
            settings.last_port = Some(port);
            modal.next_session_num += 1;
            actions.push(DialogAction::Launch(settings.quick_launch(
                name,
                host,
                port,
                modal.connect_open_in_window,
            )));
            actions.push(DialogAction::SettingsChanged {
                reload_fonts: false,
            });
            modal.close();
        } else {
            modal.connect_error = Some("Port must be 1-65535.".to_string());
        }
    }

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(4.0);

    let mut launch_spec: Option<LaunchSpec> = None;
    let mut edit_sel: Option<ProfileSelection> = None;

    ScrollArea::vertical()
        .id_salt("quick_profiles_list")
        .max_height(155.0)
        .show(ui, |ui| {
            for (mud_idx, prof) in settings.profiles.iter().enumerate() {
                card_frame(palette).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&prof.name).strong());
                        ui.label(
                            RichText::new(format!("{}:{}", prof.host, prof.port))
                                .small()
                                .monospace()
                                .color(palette.muted_fg()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Edit").clicked() {
                                edit_sel = Some(ProfileSelection::Mud(mud_idx));
                            }
                            if ui.small_button("Window").clicked() {
                                launch_spec =
                                    Some(prof.resolve_launch(&settings.global, None, true));
                            }
                            if ui.small_button("Launch").clicked() {
                                launch_spec =
                                    Some(prof.resolve_launch(&settings.global, None, false));
                            }
                        });
                    });

                    for (char_idx, ch) in prof.characters.iter().enumerate() {
                        ui.add_space(3.0);
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.label(RichText::new(&ch.name).color(palette.terminal_fg()));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Edit").clicked() {
                                        edit_sel =
                                            Some(ProfileSelection::Character(mud_idx, char_idx));
                                    }
                                    if ui.small_button("Window").clicked() {
                                        launch_spec = Some(prof.resolve_launch(
                                            &settings.global,
                                            Some(char_idx),
                                            true,
                                        ));
                                    }
                                    if ui.small_button("Launch").clicked() {
                                        launch_spec = Some(prof.resolve_launch(
                                            &settings.global,
                                            Some(char_idx),
                                            false,
                                        ));
                                    }
                                },
                            );
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });

    if let Some(sel) = edit_sel {
        modal.profile_sel = Some(sel);
        modal.connect_tab = ConnectTab::Profiles;
    }
    if let Some(spec) = launch_spec {
        actions.push(DialogAction::Launch(spec));
        modal.close();
    }
}

fn show_profiles_editor_tab(
    ui: &mut egui::Ui,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut changed = false;
    let mut launch_spec: Option<LaunchSpec> = None;

    ui.columns(2, |cols| {
        // Left column: Global -> MUD -> Character hierarchy tree
        cols[0].horizontal(|ui| {
            if ui.add(secondary_button("+ MUD", palette)).clicked() {
                settings.profiles.push(MudProfile {
                    name: format!("MUD {}", settings.profiles.len() + 1),
                    host: String::new(),
                    port: 4000,
                    layer: ScriptLayer::default(),
                    characters: Vec::new(),
                });
                modal.profile_sel = Some(ProfileSelection::Mud(settings.profiles.len() - 1));
                changed = true;
            }
            let selected_mud = match modal.profile_sel {
                Some(ProfileSelection::Mud(m)) | Some(ProfileSelection::Character(m, _)) => Some(m),
                _ => None,
            };
            if ui
                .add_enabled(
                    selected_mud.is_some(),
                    secondary_button("+ Character", palette),
                )
                .clicked()
            {
                if let Some(m) = selected_mud.filter(|&i| i < settings.profiles.len()) {
                    let chars = &mut settings.profiles[m].characters;
                    chars.push(CharacterProfile {
                        name: format!("Char{}", chars.len() + 1),
                        layer: ScriptLayer::default(),
                    });
                    modal.profile_sel = Some(ProfileSelection::Character(m, chars.len() - 1));
                    changed = true;
                }
            }
        });
        cols[0].add_space(6.0);

        ScrollArea::vertical()
            .id_salt("profiles_tree_scroll")
            .max_height(335.0)
            .show(&mut cols[0], |ui| {
                let global_selected = modal.profile_sel == Some(ProfileSelection::Global);
                if ui
                    .selectable_label(global_selected, RichText::new("Global (All MUDs)").strong())
                    .clicked()
                {
                    modal.profile_sel = Some(ProfileSelection::Global);
                }
                ui.separator();

                for (m_idx, mud) in settings.profiles.iter().enumerate() {
                    let mud_selected = modal.profile_sel == Some(ProfileSelection::Mud(m_idx));
                    if ui
                        .selectable_label(mud_selected, RichText::new(&mud.name).strong())
                        .clicked()
                    {
                        modal.profile_sel = Some(ProfileSelection::Mud(m_idx));
                    }
                    for (c_idx, ch) in mud.characters.iter().enumerate() {
                        let ch_selected =
                            modal.profile_sel == Some(ProfileSelection::Character(m_idx, c_idx));
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            if ui.selectable_label(ch_selected, &ch.name).clicked() {
                                modal.profile_sel = Some(ProfileSelection::Character(m_idx, c_idx));
                            }
                        });
                    }
                }
            });

        // Right column: DRY editor for Global, MUD Base, or Character Override
        match modal.profile_sel {
            Some(ProfileSelection::Global) => {
                cols[1].horizontal(|ui| {
                    ui.label(RichText::new("Global Scripts").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Reset Defaults").clicked() {
                            settings.global = ScriptLayer::default_global();
                            changed = true;
                        }
                    });
                });
                cols[1].label(
                    RichText::new("Applies to every MUD and character (overrideable)")
                        .small()
                        .color(palette.muted_fg()),
                );
                cols[1].add_space(6.0);
                if show_script_layer_editor(
                    &mut cols[1],
                    "global_layer",
                    "Global Script",
                    "Global Commands",
                    &mut settings.global,
                    6,
                    palette,
                ) {
                    changed = true;
                }
            }
            Some(ProfileSelection::Mud(m_idx)) if m_idx < settings.profiles.len() => {
                let mut delete_mud = false;
                let global_ref = &settings.global;
                let mud = &mut settings.profiles[m_idx];
                cols[1].label(RichText::new("MUD Base Profile").strong());
                cols[1].label(RichText::new("Inherits: Global").small().color(palette.muted_fg()));
                cols[1].add_space(4.0);

                egui::Grid::new("mud_editor_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(&mut cols[1], |ui| {
                        ui.label("Name");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut mud.name)
                                    .id(egui::Id::unique(("prof_mud_name", m_idx)))
                                    .desired_width(210.0),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Host");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut mud.host)
                                    .id(egui::Id::unique(("prof_mud_host", m_idx)))
                                    .desired_width(210.0),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Port");
                        let mut port_val = mud.port;
                        if ui
                            .add(egui::DragValue::new(&mut port_val).range(1..=65535))
                            .changed()
                        {
                            mud.port = port_val;
                            changed = true;
                        }
                        ui.end_row();
                    });

                cols[1].add_space(4.0);
                if show_script_layer_editor(
                    &mut cols[1],
                    &format!("mud_layer_{m_idx}"),
                    "Base Script",
                    "Base Commands",
                    &mut mud.layer,
                    4,
                    palette,
                ) {
                    changed = true;
                }

                cols[1].add_space(8.0);
                cols[1].horizontal(|ui| {
                    if ui.add(primary_button("Launch", palette)).clicked() && !mud.host.is_empty() {
                        launch_spec = Some(mud.resolve_launch(global_ref, None, false));
                    }
                    if ui.add(secondary_button("New Window", palette)).clicked()
                        && !mud.host.is_empty()
                    {
                        launch_spec = Some(mud.resolve_launch(global_ref, None, true));
                    }
                    if ui.add(secondary_button("Delete", palette)).clicked() {
                        delete_mud = true;
                    }
                });

                if delete_mud {
                    settings.profiles.remove(m_idx);
                    modal.profile_sel = Some(if settings.profiles.is_empty() {
                        ProfileSelection::Global
                    } else {
                        ProfileSelection::Mud(m_idx.min(settings.profiles.len() - 1))
                    });
                    changed = true;
                }
            }
            Some(ProfileSelection::Character(m_idx, c_idx))
                if m_idx < settings.profiles.len()
                    && c_idx < settings.profiles[m_idx].characters.len() =>
            {
                let mut delete_char = false;
                let parent_label = format!(
                    "Inherits: Global -> {} ({}:{})",
                    settings.profiles[m_idx].name,
                    settings.profiles[m_idx].host,
                    settings.profiles[m_idx].port
                );
                cols[1].label(RichText::new("Character Override").strong());
                cols[1].label(RichText::new(parent_label).small().color(palette.muted_fg()));
                cols[1].add_space(4.0);

                let ch = &mut settings.profiles[m_idx].characters[c_idx];
                egui::Grid::new("char_editor_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(&mut cols[1], |ui| {
                        ui.label("Character");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut ch.name)
                                    .id(egui::Id::unique(("prof_char_name", m_idx, c_idx)))
                                    .desired_width(210.0),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();
                    });

                cols[1].add_space(4.0);
                if show_script_layer_editor(
                    &mut cols[1],
                    &format!("char_layer_{m_idx}_{c_idx}"),
                    "Script",
                    "Override Commands",
                    &mut ch.layer,
                    5,
                    palette,
                ) {
                    changed = true;
                }

                cols[1].add_space(8.0);
                cols[1].horizontal(|ui| {
                    let mud = &settings.profiles[m_idx];
                    if ui.add(primary_button("Launch", palette)).clicked() && !mud.host.is_empty() {
                        launch_spec = Some(mud.resolve_launch(&settings.global, Some(c_idx), false));
                    }
                    if ui.add(secondary_button("New Window", palette)).clicked()
                        && !mud.host.is_empty()
                    {
                        launch_spec = Some(mud.resolve_launch(&settings.global, Some(c_idx), true));
                    }
                    if ui.add(secondary_button("Delete", palette)).clicked() {
                        delete_char = true;
                    }
                });

                if delete_char {
                    settings.profiles[m_idx].characters.remove(c_idx);
                    modal.profile_sel = Some(ProfileSelection::Mud(m_idx));
                    changed = true;
                }
            }
            _ => {
                cols[1].label(
                    RichText::new("Select Global, a MUD, or a Character.")
                        .small()
                        .color(palette.muted_fg()),
                );
            }
        }
    });

    if changed {
        actions.push(DialogAction::SettingsChanged {
            reload_fonts: false,
        });
    }
    if let Some(spec) = launch_spec {
        actions.push(DialogAction::Launch(spec));
        modal.close();
    }
}

/// Shared DRY editor for any `ScriptLayer` (Global, MUD Base, or Character Override).
fn show_script_layer_editor(
    ui: &mut egui::Ui,
    id_salt: &str,
    script_label: &str,
    commands_label: &str,
    layer: &mut ScriptLayer,
    rows: usize,
    palette: &ThemePalette,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(script_label).small().color(palette.muted_fg()));
        if ui
            .add(
                egui::TextEdit::singleline(&mut layer.script_file)
                    .id(egui::Id::unique((id_salt, "script")))
                    .desired_width(170.0)
                    .hint_text("optional .tin"),
            )
            .changed()
        {
            changed = true;
        }
        if ui.small_button("...").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("WinTin scripts", &["tin", "txt", "rc", "src"])
                .pick_file()
            {
                layer.script_file = path.to_string_lossy().to_string();
                changed = true;
            }
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new(commands_label).small().color(palette.muted_fg()));
    if ui
        .add(
            egui::TextEdit::multiline(&mut layer.commands)
                .id(egui::Id::unique((id_salt, "cmds")))
                .desired_width(f32::INFINITY)
                .desired_rows(rows)
                .font(egui::TextStyle::Monospace),
        )
        .changed()
    {
        changed = true;
    }
    changed
}

fn show_settings_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut open = true;
    let mut changed = false;
    let mut reload_fonts = false;

    modal_window("Settings", &mut open, Vec2::new(500.0, 390.0)).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(modal.settings_tab == SettingsTab::Display, "Display")
                .clicked()
            {
                modal.settings_tab = SettingsTab::Display;
            }
            if ui
                .selectable_label(modal.settings_tab == SettingsTab::Colors, "Colors")
                .clicked()
            {
                modal.settings_tab = SettingsTab::Colors;
            }
        });
        ui.separator();
        ui.add_space(6.0);

        match modal.settings_tab {
            SettingsTab::Display => {
                egui::Grid::new("settings_display_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label("Font");
                        egui::ComboBox::from_id_salt("font_family_combo")
                            .selected_text(&settings.font_family)
                            .width(230.0)
                            .show_ui(ui, |ui| {
                                for &choice in FONT_CHOICES {
                                    if ui
                                        .selectable_value(
                                            &mut settings.font_family,
                                            choice.to_string(),
                                            choice,
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                        reload_fonts = true;
                                    }
                                }
                            });
                        ui.end_row();

                        ui.label("Font Size");
                        if ui
                            .add(egui::Slider::new(&mut settings.font_size, 11.0..=26.0).step_by(0.5))
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Line Height");
                        if ui
                            .add(
                                egui::Slider::new(&mut settings.line_height_mult, 1.05..=1.55)
                                    .step_by(0.02),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("UI Scale");
                        if ui
                            .add(egui::Slider::new(&mut settings.ui_scale, 0.85..=1.5).step_by(0.05))
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Wrap Columns");
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !settings.auto_wrap_viewport,
                                    egui::DragValue::new(&mut settings.wrap_length)
                                        .range(10..=1000)
                                        .speed(1),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .checkbox(&mut settings.auto_wrap_viewport, "Auto-fit window")
                                .changed()
                            {
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label("Scrollback");
                        if ui
                            .add(
                                egui::DragValue::new(&mut settings.max_scrollback_lines)
                                    .range(1_000..=200_000)
                                    .speed(1000),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();
                    });
            }
            SettingsTab::Colors => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Terminal & ANSI Palette").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Reset").clicked() {
                            settings.custom_fg = None;
                            settings.custom_bg = None;
                            settings.custom_ansi_normal = None;
                            settings.custom_ansi_bright = None;
                            changed = true;
                        }
                    });
                });
                ui.add_space(6.0);

                let mut fg = settings.custom_fg.unwrap_or(palette.terminal_fg);
                let mut bg = settings.custom_bg.unwrap_or(palette.terminal_bg);
                ui.horizontal(|ui| {
                    ui.label("Text");
                    if ui.color_edit_button_srgb(&mut fg).changed() {
                        settings.custom_fg = Some(fg);
                        changed = true;
                    }
                    ui.add_space(16.0);
                    ui.label("Background");
                    if ui.color_edit_button_srgb(&mut bg).changed() {
                        settings.custom_bg = Some(bg);
                        changed = true;
                    }
                });

                ui.add_space(10.0);
                ui.label(RichText::new("ANSI 16-Color (Normal / Bright)").small().color(palette.muted_fg()));
                ui.add_space(4.0);
                let mut norm = settings.custom_ansi_normal.unwrap_or(palette.ansi_normal);
                let mut bright = settings.custom_ansi_bright.unwrap_or(palette.ansi_bright);
                let names = ["Blk", "Red", "Grn", "Yel", "Blu", "Mag", "Cyn", "Wht"];
                ui.horizontal(|ui| {
                    for i in 0..8 {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(names[i]).small());
                            if ui.color_edit_button_srgb(&mut norm[i]).changed() {
                                settings.custom_ansi_normal = Some(norm);
                                changed = true;
                            }
                            if ui.color_edit_button_srgb(&mut bright[i]).changed() {
                                settings.custom_ansi_bright = Some(bright);
                                changed = true;
                            }
                        });
                    }
                });
            }
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
            ui.add_space(4.0);
            if ui.add(secondary_button("Close", palette)).clicked() {
                modal.close();
            }
        });
    });

    if changed {
        actions.push(DialogAction::SettingsChanged { reload_fonts });
    }
    if !open {
        modal.close();
    }
}

fn show_msp_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut open = true;
    let mut changed = false;

    modal_window("MSP Sound", &mut open, Vec2::new(430.0, 230.0)).show(ctx, |ui| {
        if ui.checkbox(&mut settings.msp_active, "Enable MSP").changed() {
            changed = true;
        }
        let mut allow_tells = !settings.msp_require_newline;
        if ui.checkbox(&mut allow_tells, "Allow MSP in tells/emotes").changed() {
            settings.msp_require_newline = !allow_tells;
            changed = true;
        }
        if ui.checkbox(&mut settings.msp_echo, "Show MSP debug messages").changed() {
            changed = true;
        }

        ui.add_space(8.0);
        ui.label("Sound directory");
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(&mut settings.msp_dir)
                        .id(egui::Id::unique("msp_dir_input"))
                        .desired_width(305.0)
                        .hint_text(r"C:\Sounds"),
                )
                .changed()
            {
                changed = true;
            }
            if ui.add(secondary_button("Browse...", palette)).clicked() {
                actions.push(DialogAction::BrowseMspDir);
            }
        });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add(secondary_button("Test Bell", palette)).clicked() {
                actions.push(DialogAction::TestBell);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(primary_button("Done", palette)).clicked() {
                    modal.close();
                }
            });
        });
    });

    if changed {
        actions.push(DialogAction::SettingsChanged {
            reload_fonts: false,
        });
    }
    if !open {
        modal.close();
    }
}

fn show_shortcuts_modal(ctx: &Context, modal: &mut ModalState, palette: &ThemePalette) {
    let mut open = true;
    modal_window("Shortcuts", &mut open, Vec2::new(400.0, 320.0)).show(ctx, |ui| {
        let shortcuts = [
            ("Ctrl+K", "Connect / Profiles"),
            ("Ctrl+D", "Inspector"),
            ("Ctrl+F", "Find"),
            ("Ctrl+C / Ctrl+V", "Copy / Paste"),
            ("Ctrl+A", "Select All"),
            ("Ctrl++ / Ctrl+- / Ctrl+0", "Font Zoom"),
            ("Up / Down", "Command History"),
            ("Tab", "Complete Word"),
            ("Shift+Enter", "Multi-line Input"),
            ("PgUp / PgDn", "Scroll / Macro"),
            ("F1 - F12", "VK_F1..VK_F12 Macros"),
            ("Esc", "Close / Clear"),
        ];
        egui::Grid::new("shortcuts_grid")
            .num_columns(2)
            .spacing([16.0, 6.0])
            .show(ui, |ui| {
                for (keys, desc) in shortcuts {
                    ui.label(RichText::new(keys).monospace().strong());
                    ui.label(RichText::new(desc).color(palette.muted_fg()));
                    ui.end_row();
                }
            });
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(secondary_button("Close", palette)).clicked() {
                modal.close();
            }
        });
    });
    if !open {
        modal.close();
    }
}

fn show_about_modal(ctx: &Context, modal: &mut ModalState, palette: &ThemePalette) {
    let mut open = true;
    modal_window("About WinTin26", &mut open, Vec2::new(430.0, 240.0)).show(ctx, |ui| {
        ui.heading("WinTin26");
        ui.label("Rust port of WinTin 95 v1.80 / TinTin++ v1.64");
        ui.add_space(8.0);
        ui.label("WinTin 95 by William Lees (1996-2002) - http://wintin.org/");
        ui.label(
            RichText::new(
                "TinTin++ (public domain) by Peter Unold, Bill Reiss, David A. Wagner, \
                 Joann Ellsworth, Jeremy C. Jack, and L. Kahn.",
            )
            .small()
            .color(palette.muted_fg()),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Personal, non-commercial use on the same basis as WinTin 95 \
                 (see LICENSE and http://wintin.org/winhlp.htm#_legal).",
            )
            .small()
            .color(palette.muted_fg()),
        );
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(primary_button("OK", palette)).clicked() {
                modal.close();
            }
        });
    });
    if !open {
        modal.close();
    }
}
