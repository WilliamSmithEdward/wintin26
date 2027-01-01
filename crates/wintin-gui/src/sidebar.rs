//! Collapsible Left Sidebar (`Ctrl+B`) and centered Profiles Modal (`Ctrl+K`):
//! Pure `Global -> MUD -> Character` profile management and quick-launch.

use crate::storage::{
    default_character_script_path, detect_script_conflict, ensure_starter_script_file,
    pick_script_file, AppSettings, CharacterProfile, LaunchSpec, MudProfile, ScriptLayer,
};
use crate::theme::{
    button, card_frame, compact_button, modal_frame, text_input, ThemePalette,
};
use egui::{RichText, ScrollArea, Ui};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileSelection {
    #[default]
    Global,
    Mud(usize),
    Character(usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptConflict {
    pub target: ProfileSelection,
    pub existing: PathBuf,
    pub suggested: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct SidebarState {
    pub profile_sel: ProfileSelection,
    pub show_profiles_modal: bool,
    pub script_conflict: Option<ScriptConflict>,
    /// Tracks a brand-new character created in the current editing flow so
    /// typing its initial name updates `<mud>_<name>.tin` automatically; once
    /// established (modal closed, selection changed, script edited, or launched),
    /// existing characters never have their script path auto-overwritten.
    pub newly_created_char: Option<(usize, usize)>,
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
    palette: &ThemePalette,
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
    });
    ui.add_space(6.0);

    ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let global_sel = state.profile_sel == ProfileSelection::Global;
            if ui
                .selectable_label(
                    global_sel,
                    RichText::new("Global (All MUDs)")
                        .strong()
                        .color(palette.terminal_fg()),
                )
                .clicked()
            {
                state.profile_sel = ProfileSelection::Global;
                if open_modal_on_click {
                    actions.push(SidebarAction::OpenProfilesModal(ProfileSelection::Global));
                }
            }
            ui.separator();

            let mut add_char_for_mud: Option<usize> = None;
            let mut pending_launch: Option<(usize, usize, bool)> = None;
            for (m_idx, mud) in settings.profiles.iter().enumerate() {
                let mud_sel = state.profile_sel == ProfileSelection::Mud(m_idx);
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            mud_sel,
                            RichText::new(&mud.name)
                                .strong()
                                .color(palette.terminal_fg()),
                        )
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
                        if ui
                            .selectable_label(
                                ch_sel,
                                RichText::new(&ch.name).color(palette.terminal_fg()),
                            )
                            .clicked()
                        {
                            state.profile_sel = ProfileSelection::Character(m_idx, c_idx);
                            if open_modal_on_click {
                                actions.push(SidebarAction::OpenProfilesModal(
                                    ProfileSelection::Character(m_idx, c_idx),
                                ));
                            }
                        }
                        if show_launch_buttons {
                            if let Some(detached) = show_launch_pair_small(ui, mud) {
                                pending_launch = Some((m_idx, c_idx, detached));
                            }
                        }
                    });
                }
                ui.add_space(4.0);
            }

            if let Some((m_idx, c_idx, detached)) = pending_launch {
                if ensure_character_has_script(settings, m_idx, c_idx) {
                    changed = true;
                }
                if let Some(mud) = settings.profiles.get(m_idx) {
                    actions.push(SidebarAction::Launch(mud.resolve_launch(
                        &settings.global,
                        Some(c_idx),
                        detached,
                    )));
                }
            }
            if let Some(m_idx) = add_char_for_mud {
                let sel = add_character_with_default_script(settings, state, m_idx);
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
        state.newly_created_char = None;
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
            if show_script_layer_editor(ui, "global_layer", "Script", &mut settings.global, palette)
            {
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
                &mut mud.layer,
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
                add_character_with_default_script(settings, state, m_idx);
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

            let mud_name = settings.profiles[m_idx].name.clone();
            let old_char_name = settings.profiles[m_idx].characters[c_idx].name.clone();
            let old_default = default_character_script_path(&mud_name, &old_char_name)
                .to_string_lossy()
                .to_string();
            let existing_others = settings.collect_script_paths(Some((m_idx, Some(c_idx))));

            let mut name_changed = false;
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
                        name_changed = true;
                        *changed = true;
                    }
                    ui.end_row();
                });

            // Clear `newly_created_char` if the user navigated to a different character.
            if state.newly_created_char != Some((m_idx, c_idx)) {
                state.newly_created_char = None;
            }
            let is_new_char = state.newly_created_char == Some((m_idx, c_idx));

            if name_changed && is_new_char {
                let cur = ch.layer.script_file.trim().to_string();
                if cur.is_empty() || cur.eq_ignore_ascii_case(&old_default) {
                    let desired = default_character_script_path(&mud_name, &ch.name);
                    ch.layer.script_file = desired.to_string_lossy().to_string();
                    if let Some(suggested) = detect_script_conflict(&desired, &existing_others) {
                        state.script_conflict = Some(ScriptConflict {
                            target: ProfileSelection::Character(m_idx, c_idx),
                            existing: desired,
                            suggested,
                        });
                    } else {
                        state.script_conflict = None;
                    }
                }
            }

            ui.add_space(8.0);
            let prev_script = ch.layer.script_file.clone();
            if show_script_layer_editor(
                ui,
                &format!("char_layer_{m_idx}_{c_idx}"),
                "Script",
                &mut ch.layer,
                palette,
            ) {
                *changed = true;
                if ch.layer.script_file != prev_script {
                    // User explicitly chose/edited the script path -> it is now established.
                    state.newly_created_char = None;
                    let desired = PathBuf::from(ch.layer.script_file.trim());
                    if !desired.as_os_str().is_empty() {
                        if let Some(suggested) = detect_script_conflict(&desired, &existing_others)
                        {
                            state.script_conflict = Some(ScriptConflict {
                                target: ProfileSelection::Character(m_idx, c_idx),
                                existing: desired,
                                suggested,
                            });
                        } else {
                            state.script_conflict = None;
                        }
                    } else {
                        state.script_conflict = None;
                    }
                }
            }

            // Inline deconfliction prompt if the script already exists or belongs to another profile.
            if let Some(conflict) = state.script_conflict.clone() {
                if conflict.target == ProfileSelection::Character(m_idx, c_idx) {
                    let existing_name = conflict
                        .existing
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("script.tin");
                    let suggested_name = conflict
                        .suggested
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("script_2.tin");
                    ui.add_space(6.0);
                    card_frame(palette).show(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "'{existing_name}' already exists. Rename to '{suggested_name}'?"
                            ))
                            .small()
                            .color(palette.warning()),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.add(compact_button("Rename")).clicked() {
                                ensure_starter_script_file(
                                    &conflict.suggested,
                                    &mud_name,
                                    &ch.name,
                                );
                                ch.layer.script_file =
                                    conflict.suggested.to_string_lossy().to_string();
                                state.script_conflict = None;
                                *changed = true;
                            }
                            if ui.add(compact_button("Use Existing")).clicked() {
                                state.script_conflict = None;
                            }
                        });
                    });
                }
            }

            ui.add_space(10.0);
            let (launch_mode, delete_char) = show_profile_action_row(
                ui,
                &settings.profiles[m_idx],
                palette,
            );
            if let Some(detached) = launch_mode {
                if ensure_character_has_script(settings, m_idx, c_idx) {
                    *changed = true;
                }
                if let Some(mud) = settings.profiles.get(m_idx) {
                    actions.push(SidebarAction::Launch(mud.resolve_launch(
                        &settings.global,
                        Some(c_idx),
                        detached,
                    )));
                }
            }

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

/// Create a new character under `m_idx` with a default Windows-safe `<mud>_<char>.tin`
/// script path and trigger an inline deconfliction prompt if it already exists.
fn add_character_with_default_script(
    settings: &mut AppSettings,
    state: &mut SidebarState,
    m_idx: usize,
) -> ProfileSelection {
    let mud_name = settings.profiles[m_idx].name.clone();
    let char_name = format!("Char{}", settings.profiles[m_idx].characters.len() + 1);
    let desired = default_character_script_path(&mud_name, &char_name);
    let existing_scripts = settings.collect_script_paths(None);
    let conflict = detect_script_conflict(&desired, &existing_scripts);

    settings.profiles[m_idx].characters.push(CharacterProfile {
        name: char_name,
        layer: ScriptLayer {
            script_file: desired.to_string_lossy().to_string(),
            commands: String::new(),
        },
    });
    let c_idx = settings.profiles[m_idx].characters.len() - 1;
    let sel = ProfileSelection::Character(m_idx, c_idx);
    state.profile_sel = sel;
    state.newly_created_char = Some((m_idx, c_idx));
    state.script_conflict = conflict.map(|suggested| ScriptConflict {
        target: sel,
        existing: desired,
        suggested,
    });
    sel
}

/// Shared DRY script-file picker for any `ScriptLayer` (Global, MUD, or Character).
fn show_script_layer_editor(
    ui: &mut Ui,
    id_salt: &str,
    script_label: &str,
    layer: &mut ScriptLayer,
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
    changed
}

/// Ensure a character has a `.tin` script path assigned before launching so
/// prompt-created aliases/actions/variables auto-save cleanly even for older profiles.
fn ensure_character_has_script(settings: &mut AppSettings, m_idx: usize, c_idx: usize) -> bool {
    let Some(mud) = settings.profiles.get(m_idx) else {
        return false;
    };
    let Some(ch) = mud.characters.get(c_idx) else {
        return false;
    };
    if !ch.layer.script_file.trim().is_empty() {
        return false;
    }
    let mud_name = mud.name.clone();
    let char_name = ch.name.clone();
    let desired = default_character_script_path(&mud_name, &char_name);
    let existing = settings.collect_script_paths(Some((m_idx, Some(c_idx))));
    let final_path = match detect_script_conflict(&desired, &existing) {
        Some(suggested) => suggested,
        None => desired,
    };
    ensure_starter_script_file(&final_path, &mud_name, &char_name);
    if let Some(ch_mut) = settings
        .profiles
        .get_mut(m_idx)
        .and_then(|m| m.characters.get_mut(c_idx))
    {
        ch_mut.layer.script_file = final_path.to_string_lossy().to_string();
        return true;
    }
    false
}

/// Compact `Go` / `Win` launch buttons for Character rows in the sidebar.
/// Returns `Some(detached_window)` when clicked.
fn show_launch_pair_small(ui: &mut Ui, mud: &MudProfile) -> Option<bool> {
    let mut launch = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui
            .add_enabled(can_launch, compact_button("Win"))
            .on_hover_text("Open in new window")
            .clicked()
        {
            launch = Some(true);
        }
        if ui
            .add_enabled(can_launch, compact_button("Go"))
            .on_hover_text("Connect in tab")
            .clicked()
        {
            launch = Some(false);
        }
    });
    launch
}

/// `Connect` / `New Window` / `Delete` action row for Character editors.
/// Returns `(Option<detached_window>, delete_clicked)`.
fn show_profile_action_row(
    ui: &mut Ui,
    mud: &MudProfile,
    _palette: &ThemePalette,
) -> (Option<bool>, bool) {
    let mut launch = None;
    let mut delete_clicked = false;
    ui.horizontal(|ui| {
        let can_launch = !mud.host.trim().is_empty();
        if ui.add_enabled(can_launch, button("Connect")).clicked() {
            launch = Some(false);
        }
        if ui.add_enabled(can_launch, button("New Window")).clicked() {
            launch = Some(true);
        }
        if ui.add(button("Delete")).clicked() {
            delete_clicked = true;
        }
    });
    (launch, delete_clicked)
}
