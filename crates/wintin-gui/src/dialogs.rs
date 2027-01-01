//! Unified matte Charcoal modal dialogs:
//! - Connect & Profiles (`Global -> MUD -> Character` inheritance)
//! - Settings (Display & Colors)
//! - MSP Options
//! - Shortcuts & About

use crate::fonts::FONT_CHOICES;
use crate::storage::{AppSettings, CharacterProfile, LaunchSpec, MudProfile, ScriptLayer};
use crate::theme::{modal_window, primary_button, secondary_button, ThemePalette};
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
pub enum SettingsTab {
    #[default]
    Display,
    Colors,
}

/// Selected item inside the unified Connect / Profiles modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSelection {
    Global,
    Mud(usize),
    Character(usize, usize),
}

/// Editable draft state for modals.
#[derive(Debug, Clone, Default)]
pub struct ModalState {
    pub active: Option<ActiveModal>,
    pub profile_sel: Option<ProfileSelection>,
    pub settings_tab: SettingsTab,
}

impl ModalState {
    pub fn open_connect(&mut self, settings: &AppSettings) {
        if self.profile_sel.is_none() {
            self.profile_sel = Some(if settings.profiles.is_empty() {
                ProfileSelection::Global
            } else {
                ProfileSelection::Mud(0)
            });
        }
        self.active = Some(ActiveModal::Connect);
    }

    pub fn close(&mut self) {
        self.active = None;
    }
}

/// Actions emitted from dialogs to `WinTinApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogAction {
    Launch(LaunchSpec),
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

fn show_connect_modal(
    ctx: &Context,
    modal: &mut ModalState,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<DialogAction>,
) {
    let mut open = true;
    let mut changed = false;
    let mut launch_spec: Option<LaunchSpec> = None;

    modal_window("Connect", &mut open, Vec2::new(660.0, 430.0)).show(ctx, |ui| {
        ui.columns(2, |cols| {
            // Left column: Global -> MUD -> Character hierarchy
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
                    Some(ProfileSelection::Mud(m)) | Some(ProfileSelection::Character(m, _)) => {
                        Some(m)
                    }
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
                .max_height(345.0)
                .show(&mut cols[0], |ui| {
                    let global_selected = modal.profile_sel == Some(ProfileSelection::Global);
                    if ui
                        .selectable_label(
                            global_selected,
                            RichText::new("Global (All MUDs)").strong(),
                        )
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
                                    modal.profile_sel =
                                        Some(ProfileSelection::Character(m_idx, c_idx));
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
                        RichText::new("Applies to every MUD and character")
                            .small()
                            .color(palette.muted_fg()),
                    );
                    cols[1].add_space(6.0);
                    if show_script_layer_editor(
                        &mut cols[1],
                        "global_layer",
                        "Script",
                        "Commands",
                        &mut settings.global,
                        7,
                        palette,
                    ) {
                        changed = true;
                    }
                }
                Some(ProfileSelection::Mud(m_idx)) if m_idx < settings.profiles.len() => {
                    let mut delete_mud = false;
                    let global_ref = &settings.global;
                    let mud = &mut settings.profiles[m_idx];
                    cols[1].label(RichText::new("MUD Profile").strong());
                    cols[1].label(
                        RichText::new("Inherits: Global")
                            .small()
                            .color(palette.muted_fg()),
                    );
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
                        "Script",
                        "Commands",
                        &mut mud.layer,
                        4,
                        palette,
                    ) {
                        changed = true;
                    }

                    cols[1].add_space(8.0);
                    cols[1].horizontal(|ui| {
                        let can_launch = !mud.host.trim().is_empty();
                        if ui
                            .add_enabled(can_launch, primary_button("Connect", palette))
                            .clicked()
                        {
                            launch_spec = Some(mud.resolve_launch(global_ref, None, false));
                        }
                        if ui
                            .add_enabled(can_launch, secondary_button("New Window", palette))
                            .clicked()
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
                    cols[1].label(RichText::new("Character").strong());
                    cols[1].label(RichText::new(parent_label).small().color(palette.muted_fg()));
                    cols[1].add_space(4.0);

                    let ch = &mut settings.profiles[m_idx].characters[c_idx];
                    egui::Grid::new("char_editor_grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(&mut cols[1], |ui| {
                            ui.label("Name");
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
                        "Commands",
                        &mut ch.layer,
                        5,
                        palette,
                    ) {
                        changed = true;
                    }

                    cols[1].add_space(8.0);
                    cols[1].horizontal(|ui| {
                        let mud = &settings.profiles[m_idx];
                        let can_launch = !mud.host.trim().is_empty();
                        if ui
                            .add_enabled(can_launch, primary_button("Connect", palette))
                            .clicked()
                        {
                            launch_spec =
                                Some(mud.resolve_launch(&settings.global, Some(c_idx), false));
                        }
                        if ui
                            .add_enabled(can_launch, secondary_button("New Window", palette))
                            .clicked()
                        {
                            launch_spec =
                                Some(mud.resolve_launch(&settings.global, Some(c_idx), true));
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
    if !open {
        modal.close();
    }
}

/// Shared DRY editor for any `ScriptLayer` (Global, MUD, or Character).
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
                    .desired_width(180.0)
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
                .font(egui::FontId::monospace(13.0)),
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
                ui.label(
                    RichText::new("ANSI 16-Color (Normal / Bright)")
                        .small()
                        .color(palette.muted_fg()),
                );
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
                    ui.label(RichText::new(keys).strong());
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
