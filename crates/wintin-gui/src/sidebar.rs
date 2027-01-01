//! Unified collapsible Left Sidebar (`Ctrl+B`) and centered Profiles Modal (`Ctrl+K`):
//! - Profiles (`Global -> MUD -> Character` tree + one-click tab/window launch + modal editor)
//! - Inspector (`Definitions`, `BPP`, `Debug & Map`, `Path`)
//! - Session (toggles, script/log actions, pop-out, disconnect)
//! - Settings (Display, Colors, MSP, Shortcuts, About)

use crate::fonts::FONT_CHOICES;
use crate::panels::{show_inspector_drawer, InspectorAction, InspectorState};
use crate::storage::{AppSettings, CharacterProfile, LaunchSpec, MudProfile, ScriptLayer};
use crate::theme::{primary_button, secondary_button, ThemePalette};
use egui::{Margin, RichText, ScrollArea, Ui};
use wintin_core::WinTinEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Profiles,
    Inspector,
    Session,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileSelection {
    #[default]
    Global,
    Mud(usize),
    Character(usize, usize),
}

#[derive(Debug, Clone, Default)]
pub struct SidebarState {
    pub tab: SidebarTab,
    pub profile_sel: ProfileSelection,
    pub show_profiles_modal: bool,
    pub inspector: InspectorState,
}

/// Actions emitted from the sidebar or Profiles modal back to `WinTinApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarAction {
    Launch(LaunchSpec),
    OpenProfilesModal(ProfileSelection),
    RunCommand(String),
    SettingsChanged { reload_fonts: bool },
    ReadScript,
    WriteDefinitions,
    ToggleLog,
    DetachActiveSession,
    TestBell,
    BrowseMspDir,
}

/// Render the unified collapsible left sidebar.
pub fn show_sidebar(
    ui: &mut Ui,
    engine: &mut WinTinEngine,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
) -> Vec<SidebarAction> {
    let mut actions = Vec::new();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (tab, label) in [
            (SidebarTab::Profiles, "Profiles"),
            (SidebarTab::Inspector, "Inspect"),
            (SidebarTab::Session, "Session"),
            (SidebarTab::Settings, "Settings"),
        ] {
            let active = state.tab == tab;
            let text = RichText::new(label).color(if active {
                palette.terminal_fg()
            } else {
                palette.muted_fg()
            });
            if ui.selectable_label(active, text).clicked() {
                state.tab = tab;
            }
        }
    });
    ui.separator();
    ui.add_space(4.0);

    match state.tab {
        SidebarTab::Profiles => show_profiles_sidebar(ui, settings, state, palette, &mut actions),
        SidebarTab::Inspector => {
            for act in show_inspector_drawer(ui, engine, &mut state.inspector, palette) {
                match act {
                    InspectorAction::RunCommand(cmd) => {
                        actions.push(SidebarAction::RunCommand(cmd));
                    }
                    InspectorAction::CloseDrawer => {
                        settings.show_sidebar = false;
                        actions.push(SidebarAction::SettingsChanged {
                            reload_fonts: false,
                        });
                    }
                }
            }
        }
        SidebarTab::Session => show_session_sidebar(ui, engine, settings, palette, &mut actions),
        SidebarTab::Settings => show_settings_sidebar(ui, settings, palette, &mut actions),
    }

    actions
}

fn show_profiles_sidebar(
    ui: &mut Ui,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
    actions: &mut Vec<SidebarAction>,
) {
    show_profiles_tree(
        ui,
        "sidebar_profiles_tree",
        settings,
        state,
        palette,
        true,
        true,
        actions,
    );
}

/// Shared DRY `Global -> MUD -> Character` profile tree used by both the left sidebar
/// and the centered Profiles modal.
#[allow(clippy::too_many_arguments)]
fn show_profiles_tree(
    ui: &mut Ui,
    id_salt: &str,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
    show_launch_buttons: bool,
    open_modal_on_click: bool,
    actions: &mut Vec<SidebarAction>,
) {
    let mut changed = false;

    ui.horizontal(|ui| {
        if ui.add(secondary_button("+ MUD", palette)).clicked() {
            settings.profiles.push(MudProfile {
                name: format!("MUD {}", settings.profiles.len() + 1),
                host: String::new(),
                port: 4000,
                layer: ScriptLayer::default(),
                characters: Vec::new(),
            });
            let sel = ProfileSelection::Mud(settings.profiles.len() - 1);
            state.profile_sel = sel;
            if open_modal_on_click {
                actions.push(SidebarAction::OpenProfilesModal(sel));
            }
            changed = true;
        }
        let selected_mud = match state.profile_sel {
            ProfileSelection::Mud(m) | ProfileSelection::Character(m, _) => Some(m),
            ProfileSelection::Global => None,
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
                let sel = ProfileSelection::Character(m, chars.len() - 1);
                state.profile_sel = sel;
                if open_modal_on_click {
                    actions.push(SidebarAction::OpenProfilesModal(sel));
                }
                changed = true;
            }
        }
    });
    ui.add_space(6.0);

    ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let global_sel = state.profile_sel == ProfileSelection::Global;
            if ui
                .selectable_label(global_sel, RichText::new("Global (All MUDs)").strong())
                .clicked()
            {
                state.profile_sel = ProfileSelection::Global;
                if open_modal_on_click {
                    actions.push(SidebarAction::OpenProfilesModal(ProfileSelection::Global));
                }
            }
            ui.separator();

            for (m_idx, mud) in settings.profiles.iter().enumerate() {
                let mud_sel = state.profile_sel == ProfileSelection::Mud(m_idx);
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(mud_sel, RichText::new(&mud.name).strong())
                        .clicked()
                    {
                        state.profile_sel = ProfileSelection::Mud(m_idx);
                        if open_modal_on_click {
                            actions.push(SidebarAction::OpenProfilesModal(
                                ProfileSelection::Mud(m_idx),
                            ));
                        }
                    }
                    if show_launch_buttons {
                        show_launch_pair_small(ui, mud, &settings.global, None, actions);
                    }
                });

                for (c_idx, ch) in mud.characters.iter().enumerate() {
                    let ch_sel = state.profile_sel == ProfileSelection::Character(m_idx, c_idx);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        if ui.selectable_label(ch_sel, &ch.name).clicked() {
                            state.profile_sel = ProfileSelection::Character(m_idx, c_idx);
                            if open_modal_on_click {
                                actions.push(SidebarAction::OpenProfilesModal(
                                    ProfileSelection::Character(m_idx, c_idx),
                                ));
                            }
                        }
                        if show_launch_buttons {
                            show_launch_pair_small(
                                ui,
                                mud,
                                &settings.global,
                                Some(c_idx),
                                actions,
                            );
                        }
                    });
                }
                ui.add_space(4.0);
            }
        });

    if changed {
        actions.push(SidebarAction::SettingsChanged {
            reload_fonts: false,
        });
    }
}

fn show_session_sidebar(
    ui: &mut Ui,
    engine: &WinTinEngine,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<SidebarAction>,
) {
    ScrollArea::vertical()
        .id_salt("sidebar_session_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let has_session = engine.active_session.is_some();

            ui.label(RichText::new("Files").small().color(palette.muted_fg()));
            ui.horizontal_wrapped(|ui| {
                if ui.add(secondary_button("Read Script", palette)).clicked() {
                    actions.push(SidebarAction::ReadScript);
                }
                if ui.add(secondary_button("Write Defs", palette)).clicked() {
                    actions.push(SidebarAction::WriteDefinitions);
                }
                let log_lbl = if engine.active_session().is_some_and(|s| s.logfile.is_some()) {
                    "Stop Log"
                } else {
                    "Start Log"
                };
                if ui
                    .add_enabled(has_session, secondary_button(log_lbl, palette))
                    .clicked()
                {
                    actions.push(SidebarAction::ToggleLog);
                }
            });

            if has_session {
                ui.add_space(8.0);
                ui.label(RichText::new("Window").small().color(palette.muted_fg()));
                ui.horizontal_wrapped(|ui| {
                    if ui.add(secondary_button("Pop Out", palette)).clicked() {
                        actions.push(SidebarAction::DetachActiveSession);
                    }
                    if ui.add(secondary_button("Disconnect", palette)).clicked() {
                        actions.push(SidebarAction::RunCommand("#zap".to_string()));
                    }
                });
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("Modes").small().color(palette.muted_fg()));

            let mut sw = engine.config.speedwalk;
            if ui.checkbox(&mut sw, "Speedwalk").changed() {
                actions.push(SidebarAction::RunCommand("#speedwalk".to_string()));
            }
            let mut ec = engine.config.echo;
            if ui.checkbox(&mut ec, "Echo Debug").changed() {
                actions.push(SidebarAction::RunCommand("#echo".to_string()));
            }
            let mut ps = engine.config.presub;
            if ui.checkbox(&mut ps, "Pre-Sub Actions").changed() {
                actions.push(SidebarAction::RunCommand("#presub".to_string()));
            }
            let mut ts = engine.config.togglesubs;
            if ui.checkbox(&mut ts, "Ignore Substitutes").changed() {
                actions.push(SidebarAction::RunCommand("#togglesubs".to_string()));
            }
            let mut vb = engine.config.verbatim;
            if ui.checkbox(&mut vb, "Verbatim").changed() {
                actions.push(SidebarAction::RunCommand("#verbatim".to_string()));
            }
            let mut sp = engine.splitting;
            if ui.checkbox(&mut sp, "Split Input").changed() {
                actions.push(SidebarAction::RunCommand(if sp {
                    "#split".to_string()
                } else {
                    "#unsplit".to_string()
                }));
            }
            if ui
                .checkbox(&mut settings.raw_ansi_mode, "Raw ANSI")
                .changed()
            {
                actions.push(SidebarAction::SettingsChanged {
                    reload_fonts: false,
                });
            }

            if let Some((mut ign, mut tick)) = engine
                .active_session()
                .map(|s| (s.ignore, s.tickstatus))
            {
                ui.add_space(4.0);
                if ui.checkbox(&mut ign, "Ignore Actions").changed() {
                    actions.push(SidebarAction::RunCommand("#ignore".to_string()));
                }
                if ui.checkbox(&mut tick, "Ticker").changed() {
                    actions.push(SidebarAction::RunCommand(if tick {
                        "#tickon".to_string()
                    } else {
                        "#tickoff".to_string()
                    }));
                }
            }
        });
}

fn show_settings_sidebar(
    ui: &mut Ui,
    settings: &mut AppSettings,
    palette: &ThemePalette,
    actions: &mut Vec<SidebarAction>,
) {
    let mut changed = false;
    let mut reload_fonts = false;

    ScrollArea::vertical()
        .id_salt("sidebar_settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(RichText::new("Display").strong());
            ui.add_space(4.0);

            egui::Grid::new("sidebar_display_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    let lbl_font = ui.label("Font");
                    let combo_resp = egui::ComboBox::from_id_salt("font_family_combo")
                        .selected_text(&settings.font_family)
                        .width(150.0)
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
                    combo_resp.response.labelled_by(lbl_font.id);
                    ui.end_row();

                    let lbl_size = ui.label("Font Size");
                    let r_size = ui
                        .add(
                            egui::Slider::new(&mut settings.font_size, 11.0..=26.0)
                                .step_by(0.5)
                                .show_value(false),
                        )
                        .labelled_by(lbl_size.id);
                    if r_size.changed() {
                        changed = true;
                    }
                    ui.end_row();

                    let lbl_lh = ui.label("Line Height");
                    let r_lh = ui
                        .add(
                            egui::Slider::new(&mut settings.line_height_mult, 1.05..=1.55)
                                .step_by(0.02)
                                .show_value(false),
                        )
                        .labelled_by(lbl_lh.id);
                    if r_lh.changed() {
                        changed = true;
                    }
                    ui.end_row();

                    let lbl_scale = ui.label("UI Scale");
                    let r_scale = ui
                        .add(
                            egui::Slider::new(&mut settings.ui_scale, 0.85..=1.5)
                                .step_by(0.05)
                                .show_value(false),
                        )
                        .labelled_by(lbl_scale.id);
                    if r_scale.changed() {
                        changed = true;
                    }
                    ui.end_row();

                    let lbl_wrap = ui.label("Wrap");
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut settings.auto_wrap_viewport, "Auto")
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add_enabled(
                                !settings.auto_wrap_viewport,
                                egui::DragValue::new(&mut settings.wrap_length)
                                    .range(10..=1000)
                                    .speed(1),
                            )
                            .labelled_by(lbl_wrap.id)
                            .changed()
                        {
                            changed = true;
                        }
                    });
                    ui.end_row();

                    let lbl_scroll = ui.label("Scrollback");
                    if ui
                        .add(
                            egui::DragValue::new(&mut settings.max_scrollback_lines)
                                .range(1_000..=200_000)
                                .speed(1000),
                        )
                        .labelled_by(lbl_scroll.id)
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new("Colors").strong());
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
            ui.add_space(4.0);

            let mut fg = settings.custom_fg.unwrap_or(palette.terminal_fg);
            let mut bg = settings.custom_bg.unwrap_or(palette.terminal_bg);
            ui.horizontal(|ui| {
                ui.label("Text");
                if ui.color_edit_button_srgb(&mut fg).changed() {
                    settings.custom_fg = Some(fg);
                    changed = true;
                }
                ui.add_space(10.0);
                ui.label("Bg");
                if ui.color_edit_button_srgb(&mut bg).changed() {
                    settings.custom_bg = Some(bg);
                    changed = true;
                }
            });
            ui.add_space(6.0);

            let mut norm = settings.custom_ansi_normal.unwrap_or(palette.ansi_normal);
            let mut bright = settings.custom_ansi_bright.unwrap_or(palette.ansi_bright);
            let names = ["Blk", "Red", "Grn", "Yel", "Blu", "Mag", "Cyn", "Wht"];
            egui::Grid::new("sidebar_ansi_grid")
                .num_columns(4)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    for i in 0..8 {
                        ui.horizontal(|ui| {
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
                        if i % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("MSP Sound").strong());
            if ui.checkbox(&mut settings.msp_active, "Enable MSP").changed() {
                changed = true;
            }
            let mut allow_tells = !settings.msp_require_newline;
            if ui
                .checkbox(&mut allow_tells, "Allow in tells/emotes")
                .changed()
            {
                settings.msp_require_newline = !allow_tells;
                changed = true;
            }
            if ui.checkbox(&mut settings.msp_echo, "MSP debug").changed() {
                changed = true;
            }
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut settings.msp_dir)
                            .id(egui::Id::unique("msp_dir_input"))
                            .desired_width(155.0)
                            .hint_text("Sound folder"),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui.small_button("...").clicked() {
                    actions.push(SidebarAction::BrowseMspDir);
                }
                if ui.small_button("Bell").clicked() {
                    actions.push(SidebarAction::TestBell);
                }
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("About").strong());
            ui.label(
                RichText::new("WinTin26 - Rust port of WinTin 95 (William Lees, http://wintin.org/) and TinTin++ (public domain). Personal, non-commercial use.")
                    .small()
                    .color(palette.muted_fg()),
            );
        });

    if changed {
        actions.push(SidebarAction::SettingsChanged { reload_fonts });
    }
}

/// Render the centered `Profiles` modal dialog with dimmed backdrop.
pub fn show_profiles_modal(
    ctx: &egui::Context,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
) -> Vec<SidebarAction> {
    let mut actions = Vec::new();
    if !state.show_profiles_modal {
        return actions;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.show_profiles_modal = false;
        return actions;
    }

    // Dimmed backdrop; clicking outside closes the modal.
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("wintin_profiles_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(150));
            if resp.1.clicked() {
                state.show_profiles_modal = false;
            }
        });

    let mut open = state.show_profiles_modal;
    let mut close_clicked = false;
    let mut changed = false;

    let modal_w = (screen.width() - 48.0).clamp(480.0, 760.0);
    let modal_h = (screen.height() - 64.0).clamp(360.0, 520.0);

    egui::Window::new("Profiles")
        .id(egui::Id::unique("wintin_profiles_modal"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .fixed_size(egui::Vec2::new(modal_w, modal_h))
        .frame(
            egui::Frame::new()
                .fill(palette.panel_bg())
                .stroke(egui::Stroke::new(1.0, palette.border()))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            let body_h = (ui.available_height() - 42.0).max(200.0);
            ui.horizontal_top(|ui| {
                // Left column: Global -> MUD -> Character tree
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(210.0, body_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        show_profiles_tree(
                            ui,
                            "modal_profiles_tree",
                            settings,
                            state,
                            palette,
                            false,
                            false,
                            &mut actions,
                        );
                    },
                );

                ui.separator();

                // Right column: active selection editor
                let editor_w = (ui.available_width() - 4.0).max(260.0);
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(editor_w, body_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("modal_profile_editor_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                show_profile_editor_body(
                                    ui,
                                    settings,
                                    state,
                                    palette,
                                    &mut changed,
                                    &mut actions,
                                );
                            });
                    },
                );
            });

            ui.separator();
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(secondary_button("Close", palette)).clicked() {
                    close_clicked = true;
                }
            });
        });

    let launched = actions
        .iter()
        .any(|a| matches!(a, SidebarAction::Launch(_)));
    if !open || close_clicked || launched {
        state.show_profiles_modal = false;
    }

    if changed {
        actions.push(SidebarAction::SettingsChanged {
            reload_fonts: false,
        });
    }
    actions
}

fn show_profile_editor_body(
    ui: &mut Ui,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
    changed: &mut bool,
    actions: &mut Vec<SidebarAction>,
) {
    match state.profile_sel {
        ProfileSelection::Global => {
            ui.horizontal(|ui| {
                ui.heading("Global Scripts");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(secondary_button("Reset Defaults", palette))
                        .clicked()
                    {
                        settings.global = ScriptLayer::default_global();
                        *changed = true;
                    }
                });
            });
            ui.label(
                RichText::new("Applies to every MUD and character (overrideable)")
                    .color(palette.muted_fg()),
            );
            ui.add_space(10.0);
            if show_script_layer_editor(
                ui,
                "global_layer",
                "Script",
                "Commands",
                &mut settings.global,
                10,
                palette,
            ) {
                *changed = true;
            }
        }
        ProfileSelection::Mud(m_idx) if m_idx < settings.profiles.len() => {
            let global_ref = &settings.global;
            let mud = &mut settings.profiles[m_idx];

            ui.heading(&mud.name);
            ui.label(RichText::new("Inherits: Global").color(palette.muted_fg()));
            ui.add_space(10.0);

            egui::Grid::new("mud_tab_editor_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    let lbl_n = ui.label("Name");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut mud.name)
                                .id(egui::Id::unique(("prof_mud_name", m_idx)))
                                .desired_width(280.0),
                        )
                        .labelled_by(lbl_n.id)
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.end_row();

                    let lbl_h = ui.label("Host");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut mud.host)
                                .id(egui::Id::unique(("prof_mud_host", m_idx)))
                                .desired_width(280.0),
                        )
                        .labelled_by(lbl_h.id)
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.end_row();

                    let lbl_p = ui.label("Port");
                    let mut port_val = mud.port;
                    if ui
                        .add(egui::DragValue::new(&mut port_val).range(1..=65535))
                        .labelled_by(lbl_p.id)
                        .changed()
                    {
                        mud.port = port_val;
                        *changed = true;
                    }
                    ui.end_row();
                });

            ui.add_space(10.0);
            if show_script_layer_editor(
                ui,
                &format!("mud_layer_{m_idx}"),
                "Script",
                "Commands",
                &mut mud.layer,
                7,
                palette,
            ) {
                *changed = true;
            }

            ui.add_space(12.0);
            let delete_mud = show_profile_action_row(ui, mud, global_ref, None, palette, actions);

            if delete_mud {
                settings.profiles.remove(m_idx);
                state.profile_sel = if settings.profiles.is_empty() {
                    ProfileSelection::Global
                } else {
                    ProfileSelection::Mud(m_idx.min(settings.profiles.len() - 1))
                };
                *changed = true;
            }
        }
        ProfileSelection::Character(m_idx, c_idx)
            if m_idx < settings.profiles.len()
                && c_idx < settings.profiles[m_idx].characters.len() =>
        {
            let parent_label = format!(
                "Inherits: Global -> {} ({}:{})",
                settings.profiles[m_idx].name,
                settings.profiles[m_idx].host,
                settings.profiles[m_idx].port
            );
            let ch_title = settings.profiles[m_idx].characters[c_idx].name.clone();
            ui.heading(ch_title);
            ui.label(RichText::new(parent_label).color(palette.muted_fg()));
            ui.add_space(10.0);

            let ch = &mut settings.profiles[m_idx].characters[c_idx];
            egui::Grid::new("char_tab_editor_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    let lbl_cn = ui.label("Name");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ch.name)
                                .id(egui::Id::unique(("prof_char_name", m_idx, c_idx)))
                                .desired_width(280.0),
                        )
                        .labelled_by(lbl_cn.id)
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.end_row();
                });

            ui.add_space(10.0);
            if show_script_layer_editor(
                ui,
                &format!("char_layer_{m_idx}_{c_idx}"),
                "Script",
                "Commands",
                &mut ch.layer,
                8,
                palette,
            ) {
                *changed = true;
            }

            ui.add_space(12.0);
            let mud = &settings.profiles[m_idx];
            let delete_char =
                show_profile_action_row(ui, mud, &settings.global, Some(c_idx), palette, actions);

            if delete_char {
                settings.profiles[m_idx].characters.remove(c_idx);
                state.profile_sel = ProfileSelection::Mud(m_idx);
                *changed = true;
            }
        }
        _ => {
            state.profile_sel = ProfileSelection::Global;
        }
    }
}

/// Shared DRY editor for any `ScriptLayer` (Global, MUD, or Character).
fn show_script_layer_editor(
    ui: &mut Ui,
    id_salt: &str,
    script_label: &str,
    commands_label: &str,
    layer: &mut ScriptLayer,
    rows: usize,
    palette: &ThemePalette,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let lbl_s = ui.label(RichText::new(script_label).color(palette.muted_fg()));
        if ui
            .add(
                egui::TextEdit::singleline(&mut layer.script_file)
                    .id(egui::Id::unique((id_salt, "script")))
                    .desired_width(280.0)
                    .hint_text("optional .tin"),
            )
            .labelled_by(lbl_s.id)
            .changed()
        {
            changed = true;
        }
        if ui.add(secondary_button("...", palette)).clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("WinTin scripts", &["tin", "txt", "rc", "src"])
                .pick_file()
            {
                layer.script_file = path.to_string_lossy().to_string();
                changed = true;
            }
        }
    });
    ui.add_space(6.0);
    let lbl_c = ui.label(RichText::new(commands_label).color(palette.muted_fg()));
    if ui
        .add(
            egui::TextEdit::multiline(&mut layer.commands)
                .id(egui::Id::unique((id_salt, "cmds")))
                .desired_width(f32::INFINITY)
                .desired_rows(rows)
                .font(egui::FontId::monospace(13.5)),
        )
        .labelled_by(lbl_c.id)
        .changed()
    {
        changed = true;
    }
    changed
}

/// Shared compact `Go` / `Win` launch buttons for MUD and Character rows in the sidebar.
fn show_launch_pair_small(
    ui: &mut Ui,
    mud: &MudProfile,
    global: &ScriptLayer,
    char_idx: Option<usize>,
    actions: &mut Vec<SidebarAction>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui
            .add_enabled(can_launch, egui::Button::new("Win").small())
            .on_hover_text("Open in new window")
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, char_idx, true),
            ));
        }
        if ui
            .add_enabled(can_launch, egui::Button::new("Go").small())
            .on_hover_text("Connect in tab")
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, char_idx, false),
            ));
        }
    });
}

/// Shared `Connect` / `New Window` / `Delete` action row for MUD and Character editors.
fn show_profile_action_row(
    ui: &mut Ui,
    mud: &MudProfile,
    global: &ScriptLayer,
    char_idx: Option<usize>,
    palette: &ThemePalette,
    actions: &mut Vec<SidebarAction>,
) -> bool {
    let mut delete_clicked = false;
    ui.horizontal(|ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui
            .add_enabled(can_launch, primary_button("Connect", palette))
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, char_idx, false),
            ));
        }
        if ui
            .add_enabled(can_launch, secondary_button("New Window", palette))
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, char_idx, true),
            ));
        }
        if ui.add(secondary_button("Delete", palette)).clicked() {
            delete_clicked = true;
        }
    });
    delete_clicked
}
