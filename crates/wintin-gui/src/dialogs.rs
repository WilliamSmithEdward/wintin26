//! Modern 2026 modal dialogs honoring WinTin 95's classic dialogs:
//! - Quick Connect & Saved Profiles (`ConnectDialog.cpp` — defaults to `slothmud.org:6101`)
//! - Appearance, Fonts, Wrap Length & ANSI Color Editor (`WrapLength.cpp` + `IDD_ANSICOLOUR`)
//! - MSP Sound Protocol Options (`MSPOptions.cpp`)
//! - Keyboard Shortcuts & About WinTin26 (`IDD_ABOUTBOX`)

use crate::fonts::FONT_CHOICES;
use crate::storage::{AppSettings, MudProfile};
use crate::theme::{ThemePalette, ThemePreset};
use egui::{Align2, Color32, Context, CornerRadius, Margin, RichText, ScrollArea, Stroke, Vec2};

/// Active modal dialog (only one modal open at a time for crisp UX).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModal {
    Connect,
    Settings,
    MspOptions,
    Shortcuts,
    About,
}

/// Editable draft state for modals.
#[derive(Debug, Clone)]
pub struct ModalState {
    pub active: Option<ActiveModal>,
    pub connect_name: String,
    pub connect_host: String,
    pub connect_port: String,
    pub connect_error: Option<String>,
    pub connect_focus_host: bool,
    pub settings_tab: SettingsTab,
    pub next_session_num: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    ThemeAndColors,
    TypographyAndWrap,
}

impl Default for ModalState {
    fn default() -> Self {
        Self {
            active: None,
            connect_name: String::new(),
            connect_host: String::new(),
            connect_port: String::new(),
            connect_error: None,
            connect_focus_host: false,
            settings_tab: SettingsTab::ThemeAndColors,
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
        self.active = Some(ActiveModal::Connect);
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
    Connect {
        name: String,
        host: String,
        port: u16,
    },
    LaunchDemoMud,
    SettingsChanged {
        reload_fonts: bool,
    },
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

    // Dimmed full-viewport modal backdrop blocks clicks and focus from leaking
    // to background widgets (terminal, command bar, inspector) while a modal is open.
    let screen_rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("wintin_modal_backdrop"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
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
        // Only split single-colon `host:port` (avoid mangling IPv6 addresses).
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

/// Derive a clean default session name when the optional Session Name field is left empty.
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
    let host_id = egui::Id::unique("connect_mud_host");
    let port_id = egui::Id::unique("connect_mud_port");
    let name_id = egui::Id::unique("connect_session_name");

    egui::Window::new("Connect to MUD")
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(490.0, 395.0))
        .show(ctx, |ui| {
            ui.label(
                RichText::new("Enter a MUD host and port (or host:port) and press Enter, or launch a saved profile below.")
                    .small()
                    .color(palette.muted_fg()),
            );
            ui.add_space(8.0);

            let mut submit_connect = false;

            egui::Grid::new("connect_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    let lbl_host = ui.label("MUD Host:");
                    let host_resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut modal.connect_host)
                                .id(host_id)
                                .desired_width(315.0)
                                .hint_text("e.g. mud.example.com or host:port"),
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

                    let lbl_port = ui.label("Port:");
                    let port_resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut modal.connect_port)
                                .id(port_id)
                                .desired_width(110.0)
                                .hint_text("e.g. 4000"),
                        )
                        .labelled_by(lbl_port.id);
                    if port_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit_connect = true;
                    }
                    ui.end_row();

                    let lbl_name = ui.label("Session Name:");
                    let name_resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut modal.connect_name)
                                .id(name_id)
                                .desired_width(315.0)
                                .hint_text(format!("Optional (auto, e.g. ses{})", modal.next_session_num)),
                        )
                        .labelled_by(lbl_name.id);
                    if name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit_connect = true;
                    }
                    ui.end_row();
                });

            if let Some(err) = &modal.connect_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).small().color(palette.danger()));
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let connect_btn = egui::Button::new(
                    RichText::new("Connect").strong().color(Color32::WHITE),
                )
                .fill(palette.accent());

                if ui.add(connect_btn).clicked() {
                    submit_connect = true;
                }

                if ui.button("Save as Profile").clicked() {
                    let (host, port_str) =
                        parse_connect_host_port(&modal.connect_host, &modal.connect_port);
                    if host.is_empty() {
                        modal.connect_error =
                            Some("Enter a MUD host before saving a profile.".to_string());
                    } else if let Some(port) = port_str.parse::<u16>().ok().filter(|&p| p > 0) {
                        let name = derive_default_session_name(
                            &modal.connect_name,
                            &host,
                            modal.next_session_num,
                        );
                        modal.connect_host = host.clone();
                        modal.connect_port = port.to_string();
                        modal.connect_error = None;
                        settings.profiles.retain(|p| p.name != name);
                        settings.profiles.push(MudProfile {
                            name,
                            host,
                            port,
                            startup_script: String::new(),
                        });
                        actions.push(DialogAction::SettingsChanged {
                            reload_fonts: false,
                        });
                    } else {
                        modal.connect_error =
                            Some("Port must be a valid number between 1 and 65535.".to_string());
                    }
                }

                let has_any = !modal.connect_host.is_empty()
                    || !modal.connect_port.is_empty()
                    || !modal.connect_name.is_empty();
                if ui.add_enabled(has_any, egui::Button::new("Clear")).clicked() {
                    modal.connect_host.clear();
                    modal.connect_port.clear();
                    modal.connect_name.clear();
                    modal.connect_error = None;
                    modal.connect_focus_host = true;
                }

                if ui.button("Launch Local Demo MUD").clicked() {
                    actions.push(DialogAction::LaunchDemoMud);
                    modal.close();
                }
            });

            if submit_connect {
                let (host, port_str) =
                    parse_connect_host_port(&modal.connect_host, &modal.connect_port);
                let port_res = port_str.parse::<u16>();

                if host.is_empty() {
                    modal.connect_error =
                        Some("Specify the address of the MUD (e.g. mud.example.com).".to_string());
                } else if let Some(port) = port_res.ok().filter(|&p| p > 0) {
                    let name = derive_default_session_name(
                        &modal.connect_name,
                        &host,
                        modal.next_session_num,
                    );
                    settings.last_host = host.clone();
                    settings.last_port = Some(port);
                    modal.next_session_num += 1;
                    actions.push(DialogAction::Connect { name, host, port });
                    actions.push(DialogAction::SettingsChanged {
                        reload_fonts: false,
                    });
                    modal.close();
                } else {
                    modal.connect_error =
                        Some("Port must be a valid number between 1 and 65535.".to_string());
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.label(RichText::new("Saved Profiles").strong().small());
            ui.add_space(4.0);

            let mut delete_idx: Option<usize> = None;
            let mut launch_profile: Option<MudProfile> = None;
            let mut fill_profile: Option<MudProfile> = None;

            ScrollArea::vertical()
                .id_salt("connect_profiles_scroll")
                .max_height(145.0)
                .show(ui, |ui| {
                    if settings.profiles.is_empty() {
                        ui.label(
                            RichText::new("No saved profiles yet. Enter a server above and click Save as Profile.")
                                .small()
                                .italics()
                                .color(palette.muted_fg()),
                        );
                    }
                    for (idx, prof) in settings.profiles.iter().enumerate() {
                        egui::Frame::new()
                            .fill(palette.surface_bg())
                            .stroke(Stroke::new(1.0, palette.border()))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&prof.name).strong());
                                    ui.label(
                                        RichText::new(format!("{}:{}", prof.host, prof.port))
                                            .small()
                                            .monospace()
                                            .color(palette.muted_fg()),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("Delete").clicked() {
                                                delete_idx = Some(idx);
                                            }
                                            if ui
                                                .small_button("Edit")
                                                .on_hover_text("Copy into the fields above")
                                                .clicked()
                                            {
                                                fill_profile = Some(prof.clone());
                                            }
                                            if ui
                                                .small_button("Launch")
                                                .on_hover_text(format!(
                                                    "Connect to {} ({}:{})",
                                                    prof.name, prof.host, prof.port
                                                ))
                                                .clicked()
                                            {
                                                launch_profile = Some(prof.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                });

            if let Some(idx) = delete_idx {
                settings.profiles.remove(idx);
                actions.push(DialogAction::SettingsChanged {
                    reload_fonts: false,
                });
            }
            if let Some(prof) = fill_profile {
                modal.connect_name = prof.name;
                modal.connect_host = prof.host;
                modal.connect_port = prof.port.to_string();
                modal.connect_error = None;
                modal.connect_focus_host = true;
            }
            if let Some(prof) = launch_profile {
                actions.push(DialogAction::Connect {
                    name: prof.name,
                    host: prof.host,
                    port: prof.port,
                });
                modal.close();
            }
        });

    if !open {
        modal.close();
    }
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

    egui::Window::new("Appearance, Fonts & Wrapping")
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(560.0, 470.0))
        .show(ctx, |ui| {
            ui.set_max_width(544.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        modal.settings_tab == SettingsTab::ThemeAndColors,
                        "Themes & ANSI Colors",
                    )
                    .clicked()
                {
                    modal.settings_tab = SettingsTab::ThemeAndColors;
                }
                if ui
                    .selectable_label(
                        modal.settings_tab == SettingsTab::TypographyAndWrap,
                        "Font, Wrap & Scrollback",
                    )
                    .clicked()
                {
                    modal.settings_tab = SettingsTab::TypographyAndWrap;
                }
            });
            ui.separator();

            match modal.settings_tab {
                SettingsTab::ThemeAndColors => {
                    ui.label(RichText::new("Theme Preset").strong());
                    ui.add_space(6.0);

                    // Clean 3x2 grid of theme preview cards (never overflows modal width).
                    egui::Grid::new("theme_preset_grid")
                        .num_columns(3)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            for (idx, &preset) in ThemePreset::ALL.iter().enumerate() {
                                let active = settings.theme == preset;
                                let p_pal = preset.palette();
                                let frame = egui::Frame::new()
                                    .fill(p_pal.terminal_bg())
                                    .stroke(Stroke::new(
                                        if active { 2.0 } else { 1.0 },
                                        if active { palette.accent() } else { palette.border() },
                                    ))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(8, 7));

                                let resp = frame
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_min_width(150.0);
                                            ui.set_max_width(150.0);
                                            ui.label(
                                                RichText::new(preset.display_name())
                                                    .small()
                                                    .strong()
                                                    .color(p_pal.terminal_fg()),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for c in p_pal.ansi_normal.iter().skip(1).take(6) {
                                                    let (r, _) = ui.allocate_exact_size(
                                                        Vec2::new(20.0, 7.0),
                                                        egui::Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        r,
                                                        CornerRadius::same(2),
                                                        ThemePalette::rgb(*c),
                                                    );
                                                }
                                            });
                                        });
                                    })
                                    .response
                                    .interact(egui::Sense::click());

                                if resp.clicked() {
                                    settings.theme = preset;
                                    settings.custom_fg = None;
                                    settings.custom_bg = None;
                                    settings.custom_ansi_normal = None;
                                    settings.custom_ansi_bright = None;
                                    changed = true;
                                }

                                if idx % 3 == 2 {
                                    ui.end_row();
                                }
                            }
                        });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom Color Overrides").strong());
                        if ui.small_button("Reset to Theme").clicked() {
                            settings.custom_fg = None;
                            settings.custom_bg = None;
                            settings.custom_ansi_normal = None;
                            settings.custom_ansi_bright = None;
                            changed = true;
                        }
                    });
                    ui.add_space(4.0);

                    let mut fg = settings.custom_fg.unwrap_or(palette.terminal_fg);
                    let mut bg = settings.custom_bg.unwrap_or(palette.terminal_bg);
                    ui.horizontal(|ui| {
                        ui.label("Text Color:");
                        if ui.color_edit_button_srgb(&mut fg).changed() {
                            settings.custom_fg = Some(fg);
                            changed = true;
                        }
                        ui.add_space(16.0);
                        ui.label("Background Color:");
                        if ui.color_edit_button_srgb(&mut bg).changed() {
                            settings.custom_bg = Some(bg);
                            changed = true;
                        }
                    });

                    ui.add_space(8.0);
                    ui.label(RichText::new("ANSI 16-Color Palette (Normal & Bright/Light)").small().color(palette.muted_fg()));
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
                SettingsTab::TypographyAndWrap => {
                    egui::Grid::new("settings_typo_grid")
                        .num_columns(2)
                        .spacing([14.0, 10.0])
                        .show(ui, |ui| {
                            ui.label("Terminal Font:");
                            egui::ComboBox::from_id_salt("font_family_combo")
                                .selected_text(&settings.font_family)
                                .width(260.0)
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

                            ui.label("Font Size (pt):");
                            if ui
                                .add(egui::Slider::new(&mut settings.font_size, 10.0..=26.0).step_by(0.5))
                                .changed()
                            {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label("Line Height:");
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

                            ui.label("Wrap at Column (10-1000):");
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut settings.wrap_length)
                                            .range(10..=1000)
                                            .speed(1),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                if ui
                                    .checkbox(
                                        &mut settings.auto_wrap_viewport,
                                        "Auto-fit window width",
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            });
                            ui.end_row();

                            ui.label("Max Scrollback Lines:");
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
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                ui.add_space(4.0);
                if ui.button("Close").clicked() {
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

    egui::Window::new("MUD Sound Protocol (MSP)")
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(430.0, 260.0))
        .show(ctx, |ui| {
            if ui
                .checkbox(&mut settings.msp_active, "Enable MSP Sounds")
                .changed()
            {
                changed = true;
            }
            let mut allow_tells = !settings.msp_require_newline;
            if ui
                .checkbox(&mut allow_tells, "Allow MSP commands in Tells/Emotes")
                .changed()
            {
                settings.msp_require_newline = !allow_tells;
                changed = true;
            }
            if ui
                .checkbox(&mut settings.msp_echo, "Display MSP debug information")
                .changed()
            {
                changed = true;
            }

            ui.add_space(8.0);
            ui.label("Directory for sound files (strictly confined, path traversal blocked):");
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut settings.msp_dir)
                            .id(egui::Id::unique("msp_dir_input"))
                            .desired_width(305.0)
                            .hint_text(r"e.g. C:\Sounds\MudSounds"),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui.button("Browse...").clicked() {
                    actions.push(DialogAction::BrowseMspDir);
                }
            });

            ui.add_space(10.0);
            ui.label(
                RichText::new(
                    "Security: WinTin26 strictly blocks '..', drive letters, UNC paths, and remote URL auto-downloads in MSP triggers.",
                )
                .small()
                .color(palette.muted_fg()),
            );

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Test Bell").clicked() {
                    actions.push(DialogAction::TestBell);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Done").clicked() {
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
    egui::Window::new("Keyboard Shortcuts")
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(420.0, 310.0))
        .show(ctx, |ui| {
            let shortcuts = [
                ("Ctrl+K", "Quick Connect / Saved Profiles"),
                ("Ctrl+D", "Toggle Definitions & Inspector Drawer"),
                ("Ctrl+F", "Find in Scrollback Buffer"),
                ("Ctrl+C / Ctrl+V", "Copy Selection / Paste to Input"),
                ("Ctrl+A", "Select Entire Scrollback Buffer"),
                ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom Terminal Font Size"),
                ("Up / Down", "Smart Prefix Command History"),
                ("Tab", "Complete Word / Cycle Candidates"),
                ("Shift+Enter", "Insert Newline (Multi-line Batch)"),
                ("PgUp / PgDn", "Scroll Output (or VK_PGUP/VK_PGDN Macro)"),
                ("F1 - F12", "Trigger VK_F1..VK_F12 Macro Aliases"),
                ("Escape", "Close Modal / Find, or Clear Input"),
            ];
            egui::Grid::new("shortcuts_grid")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    for (keys, desc) in shortcuts {
                        ui.label(RichText::new(keys).monospace().strong().color(palette.accent()));
                        ui.label(desc);
                        ui.end_row();
                    }
                });
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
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
    egui::Window::new("About WinTin26")
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(430.0, 270.0))
        .show(ctx, |ui| {
            ui.heading(RichText::new("WinTin26").color(palette.accent()));
            ui.label(
                RichText::new("Modernized Rust Port of WinTin 95 v1.80 / TinTin++ v1.64")
                    .strong(),
            );
            ui.add_space(8.0);
            ui.label(
                "Original TinTin(++) engine by Peter Unold, Bill Reiss, David A. Wagner, \
                 Joann Ellsworth, Jeremy C. Jack, and L. Kahn.",
            );
            ui.add_space(4.0);
            ui.label(
                "Original WinTin 95 Windows implementation by William Lees (1996-2002) - http://wintin.org/",
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Distributed for personal, non-commercial use on the same basis as WinTin 95 \
                     (see LICENSE and http://wintin.org/winhlp.htm#_legal).",
                )
                .small()
                .color(palette.muted_fg()),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "WinTin26 preserves full TinTin++/WinTin scripting, triggers, highlights, \
                     paths, ticks, MSP, and BPP compatibility in safe Rust with a modern \
                     GPU-accelerated 2026 desktop interface.",
                )
                .small()
                .color(palette.muted_fg()),
            );
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("OK").clicked() {
                    modal.close();
                }
            });
        });
    if !open {
        modal.close();
    }
}
