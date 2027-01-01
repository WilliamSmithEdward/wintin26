//! Collapsible Left Sidebar (`Ctrl+B`) and centered Profiles Modal (`Ctrl+K`):
//! Pure `Global -> MUD -> Character` profile management and quick-launch.

use crate::storage::{
    pick_script_file, AppSettings, CharacterProfile, LaunchSpec, MudProfile, ScriptLayer,
};
use crate::theme::{
    button, compact_button, modal_frame, text_area, text_input, ThemePalette,
};
use egui::{RichText, ScrollArea, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileSelection {
    #[default]
    Global,
    Mud(usize),
    Character(usize, usize),
}

#[derive(Debug, Clone, Default)]
pub struct SidebarState {
    pub profile_sel: ProfileSelection,
    pub show_profiles_modal: bool,
}

/// Actions emitted from the Profiles sidebar or modal back to `WinTinApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarAction {
    Launch(LaunchSpec),
    OpenProfilesModal(ProfileSelection),
    SettingsChanged,
}

/// Render the collapsible left Profiles sidebar.
pub fn show_sidebar(
    ui: &mut Ui,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    palette: &ThemePalette,
) -> Vec<SidebarAction> {
    let mut actions = Vec::new();
    show_profiles_tree(
        ui,
        "sidebar_profiles_tree",
        settings,
        state,
        palette,
        true,
        true,
        &mut actions,
    );
    actions
}

/// Shared DRY `Global -> MUD -> Character` profile tree used by both the left sidebar
/// and the centered Profiles modal.
#[allow(clippy::too_many_arguments)]
fn show_profiles_tree(
    ui: &mut Ui,
    id_salt: &str,
    settings: &mut AppSettings,
    state: &mut SidebarState,
    _palette: &ThemePalette,
    show_launch_buttons: bool,
    open_modal_on_click: bool,
    actions: &mut Vec<SidebarAction>,
) {
    let mut changed = false;

    ui.horizontal(|ui| {
        if ui.add(button("+ MUD")).clicked() {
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
            .add_enabled(selected_mud.is_some(), button("+ Character"))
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

            let mut add_char_for_mud: Option<usize> = None;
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
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .add(compact_button("+"))
                                    .on_hover_text("Add character")
                                    .clicked()
                                {
                                    add_char_for_mud = Some(m_idx);
                                }
                            },
                        );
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
                            show_launch_pair_small(ui, mud, &settings.global, c_idx, actions);
                        }
                    });
                }
                ui.add_space(4.0);
            }

            if let Some(m_idx) = add_char_for_mud {
                let chars = &mut settings.profiles[m_idx].characters;
                chars.push(CharacterProfile {
                    name: format!("Char{}", chars.len() + 1),
                    layer: ScriptLayer::default(),
                });
                let sel = ProfileSelection::Character(m_idx, chars.len() - 1);
                state.profile_sel = sel;
                if open_modal_on_click {
                    actions.push(SidebarAction::OpenProfilesModal(sel));
                }
                changed = true;
            }
        });

    if changed {
        actions.push(SidebarAction::SettingsChanged);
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
            ui.painter().rect_filled(screen, 0.0, palette.backdrop_fill());
            if resp.1.clicked() {
                state.show_profiles_modal = false;
            }
        });

    let mut close_clicked = false;
    let mut changed = false;

    let modal_w = (screen.width() - 48.0).clamp(480.0, 760.0);
    let modal_h = (screen.height() - 64.0).clamp(380.0, 540.0);

    egui::Window::new("Profiles")
        .id(egui::Id::unique("wintin_profiles_modal"))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .fixed_size(egui::Vec2::new(modal_w, modal_h))
        .frame(modal_frame(palette))
        .show(ctx, |ui| {
            // Custom modal header with pointing-hand `×` close button.
            ui.horizontal(|ui| {
                ui.heading("Profiles");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (x_rect, x_resp) =
                        ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::click());
                    let x_resp = x_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if x_resp.hovered() {
                        ui.painter().rect_filled(
                            x_rect,
                            egui::CornerRadius::same(4),
                            palette.hover_bg(),
                        );
                    }
                    let c = x_rect.center();
                    let d = 5.0f32;
                    let stroke = egui::Stroke::new(
                        1.5,
                        if x_resp.hovered() {
                            palette.terminal_fg()
                        } else {
                            palette.muted_fg()
                        },
                    );
                    ui.painter().line_segment(
                        [egui::Pos2::new(c.x - d, c.y - d), egui::Pos2::new(c.x + d, c.y + d)],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [egui::Pos2::new(c.x + d, c.y - d), egui::Pos2::new(c.x - d, c.y + d)],
                        stroke,
                    );
                    if x_resp.clicked() {
                        close_clicked = true;
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);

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
                if ui.add(button("Close")).clicked() {
                    close_clicked = true;
                }
            });
        });

    let launched = actions
        .iter()
        .any(|a| matches!(a, SidebarAction::Launch(_)));
    if close_clicked || launched {
        state.show_profiles_modal = false;
    }

    if changed {
        actions.push(SidebarAction::SettingsChanged);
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
                    if ui.add(button("Reset Defaults")).clicked() {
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
                8,
                palette,
            ) {
                *changed = true;
            }
        }
        ProfileSelection::Mud(m_idx) if m_idx < settings.profiles.len() => {
            let mud = &mut settings.profiles[m_idx];

            ui.heading(&mud.name);
            ui.label(RichText::new("Inherits: Global").color(palette.muted_fg()));
            ui.add_space(8.0);

            egui::Grid::new("mud_tab_editor_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    let lbl_n = ui.label("Name");
                    if ui
                        .add(
                            text_input(&mut mud.name)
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
                            text_input(&mut mud.host)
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

            ui.add_space(8.0);
            if show_script_layer_editor(
                ui,
                &format!("mud_layer_{m_idx}"),
                "Script",
                "Commands",
                &mut mud.layer,
                5,
                palette,
            ) {
                *changed = true;
            }

            ui.add_space(10.0);
            let mut add_char = false;
            let mut delete_mud = false;
            ui.horizontal(|ui| {
                if ui.add(button("+ Add Character")).clicked() {
                    add_char = true;
                }
                if ui.add(button("Delete MUD")).clicked() {
                    delete_mud = true;
                }
            });

            if add_char {
                let chars = &mut settings.profiles[m_idx].characters;
                chars.push(CharacterProfile {
                    name: format!("Char{}", chars.len() + 1),
                    layer: ScriptLayer::default(),
                });
                state.profile_sel = ProfileSelection::Character(m_idx, chars.len() - 1);
                *changed = true;
            } else if delete_mud {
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
                            text_input(&mut ch.name)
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

            ui.add_space(8.0);
            if show_script_layer_editor(
                ui,
                &format!("char_layer_{m_idx}_{c_idx}"),
                "Script",
                "Commands",
                &mut ch.layer,
                6,
                palette,
            ) {
                *changed = true;
            }

            ui.add_space(10.0);
            let mud = &settings.profiles[m_idx];
            let delete_char =
                show_profile_action_row(ui, mud, &settings.global, c_idx, palette, actions);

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
                text_input(&mut layer.script_file)
                    .id(egui::Id::unique((id_salt, "script")))
                    .desired_width(280.0)
                    .hint_text("optional .tin"),
            )
            .labelled_by(lbl_s.id)
            .changed()
        {
            changed = true;
        }
        if ui.add(button("...")).clicked() {
            if let Some(path) = pick_script_file() {
                layer.script_file = path.to_string_lossy().to_string();
                changed = true;
            }
        }
    });
    ui.add_space(6.0);
    let lbl_c = ui.label(RichText::new(commands_label).color(palette.muted_fg()));
    if ui
        .add(
            text_area(&mut layer.commands)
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

/// Compact `Go` / `Win` launch buttons for Character rows in the sidebar.
fn show_launch_pair_small(
    ui: &mut Ui,
    mud: &MudProfile,
    global: &ScriptLayer,
    char_idx: usize,
    actions: &mut Vec<SidebarAction>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui
            .add_enabled(can_launch, compact_button("Win"))
            .on_hover_text("Open in new window")
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, Some(char_idx), true),
            ));
        }
        if ui
            .add_enabled(can_launch, compact_button("Go"))
            .on_hover_text("Connect in tab")
            .clicked()
        {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, Some(char_idx), false),
            ));
        }
    });
}

/// `Connect` / `New Window` / `Delete` action row for Character editors.
fn show_profile_action_row(
    ui: &mut Ui,
    mud: &MudProfile,
    global: &ScriptLayer,
    char_idx: usize,
    _palette: &ThemePalette,
    actions: &mut Vec<SidebarAction>,
) -> bool {
    let mut delete_clicked = false;
    ui.horizontal(|ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui.add_enabled(can_launch, button("Connect")).clicked() {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, Some(char_idx), false),
            ));
        }
        if ui.add_enabled(can_launch, button("New Window")).clicked() {
            actions.push(SidebarAction::Launch(
                mud.resolve_launch(global, Some(char_idx), true),
            ));
        }
        if ui.add(button("Delete")).clicked() {
            delete_clicked = true;
        }
    });
    delete_clicked
}
