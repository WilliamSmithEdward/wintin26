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
            connect_name: "ses1".to_string(),
            connect_host: "slothmud.org".to_string(),
            connect_port: "6101".to_string(),
            connect_error: None,
            settings_tab: SettingsTab::ThemeAndColors,
            next_session_num: 1,
        }
    }
}

impl ModalState {
    pub fn open_connect(&mut self, settings: &AppSettings) {
        self.connect_name = format!("ses{}", self.next_session_num);
        self.connect_host = settings.last_host.clone();
        self.connect_port = settings.last_port.to_string();
        self.connect_error = None;
        self.active = Some(ActiveModal::Connect);
    }

    pub fn close(&mut self) {
        self.active = None;
        self.connect_error = None;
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

    match kind {
        ActiveModal::Connect => show_connect_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::Settings => show_settings_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::MspOptions => show_msp_modal(ctx, modal, settings, palette, &mut actions),
        ActiveModal::Shortcuts => show_shortcuts_modal(ctx, modal, palette),
        ActiveModal::About => show_about_modal(ctx, modal, palette),
    }

    actions
}

fn show_connect_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut open = true;
    egui::Window::new("Connect to MUD")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(470.0, 380.0))
        .show(ctx, |ui| {
            ui.label(
                RichText::new("Enter a MUD server address or pick a saved profile.")
                    .small()
                    .color(palette.muted_fg()),
            );
            ui.add_space(8.0);

            egui::Grid::new("connect_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    let lbl_name = ui.label("Session Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.connect_name)
                            .desired_width(300.0)
                            .hint_text("ses1"),
                    )
                    .labelled_by(lbl_name.id);
                    ui.end_row();

                    let lbl_host = ui.label("MUD Host:");
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.connect_host)
                            .desired_width(300.0)
                            .hint_text("e.g. slothmud.org"),
                    )
                    .labelled_by(lbl_host.id);
                    ui.end_row();

                    let lbl_port = ui.label("Port:");
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.connect_port)
                            .desired_width(110.0)
                            .hint_text("e.g. 6101"),
                    )
                    .labelled_by(lbl_port.id);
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
                    let host = modal.connect_host.trim();
                    let name = modal.connect_name.trim();
                    let port_res = modal.connect_port.trim().parse::<u16>();

                    if name.is_empty() {
                        modal.connect_error = Some("Please enter a session name.".to_string());
                    } else if host.is_empty() {
                        modal.connect_error =
                            Some("Specify the full address of the MUD (e.g. slothmud.org).".to_string());
                    } else if let Some(port) = port_res.ok().filter(|&p| p > 0) {
                        settings.last_host = host.to_string();
                        settings.last_port = port;
                        modal.next_session_num += 1;
                        actions.push(DialogAction::Connect {
                            name: name.to_string(),
                            host: host.to_string(),
                            port,
                        });
                        actions.push(DialogAction::SettingsChanged {
                            reload_fonts: false,
                        });
                        modal.close();
                    } else {
                        modal.connect_error =
                            Some("Port must be a valid number between 1 and 65535.".to_string());
                    }
                }

                if ui.button("Save as Profile").clicked() {
                    if let Ok(port) = modal.connect_port.trim().parse::<u16>() {
                        let host = modal.connect_host.trim().to_string();
                        let name = modal.connect_name.trim().to_string();
                        if !host.is_empty() && !name.is_empty() {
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
                        }
                    }
                }

                if ui.button("Launch Local Demo MUD").clicked() {
                    actions.push(DialogAction::LaunchDemoMud);
                    modal.close();
                }
            });

            ui.add_space(10.0);
            ui.separator();
            ui.label(RichText::new("Saved Profiles").strong().small());
            ui.add_space(4.0);

            let mut delete_idx: Option<usize> = None;
            let mut launch_profile: Option<MudProfile> = None;

            ScrollArea::vertical()
                .id_salt("connect_profiles_scroll")
                .max_height(145.0)
                .show(ui, |ui| {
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
                                            if ui.small_button("Connect").clicked() {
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
            if let Some(prof) = launch_profile {
                settings.last_host = prof.host.clone();
                settings.last_port = prof.port;
                actions.push(DialogAction::Connect {
                    name: prof.name,
                    host: prof.host,
                    port: prof.port,
                });
                actions.push(DialogAction::SettingsChanged {
                    reload_fonts: false,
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
