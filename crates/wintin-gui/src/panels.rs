//! Collapsible Right-Side Inspector Drawer (`Ctrl+D`):
//! 1. Definitions Editor (modernized successor to `CTinEditView` — Actions, Aliases,
//!    Highlights with color swatches, Substitutes, Antisubstitutes, Variables, Pathdirs,
//!    plus an interactive Live Trigger Tester sandbox!)
//! 2. BPP Smart Client (faithful fixed replacement for `CMudSheet` / `CContentPage`)
//! 3. Debug & Mapper Log (`#debug` stream + safe in-memory `#winmap` events)
//! 4. Path Visualizer (`#path` steps + quick Mark / Return / Unpath / Save controls)

use crate::theme::ThemePalette;
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};
use wintin_core::action::{apply_captures, test_action_pattern, ActionVars};
use wintin_core::highlight::is_valid_highlight_spec;
use wintin_core::variable::substitute_myvars_cow;
use wintin_core::{ListMode, WinTinEngine, WIN_DEBUG};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Definitions,
    SmartClient,
    DebugAndMap,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefCategory {
    #[default]
    Actions,
    Aliases,
    Highlights,
    Substitutes,
    Antisubstitutes,
    Variables,
    Pathdirs,
}

impl DefCategory {
    pub const ALL: &'static [DefCategory] = &[
        DefCategory::Actions,
        DefCategory::Aliases,
        DefCategory::Highlights,
        DefCategory::Substitutes,
        DefCategory::Antisubstitutes,
        DefCategory::Variables,
        DefCategory::Pathdirs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Actions => "Actions",
            Self::Aliases => "Aliases",
            Self::Highlights => "Highlights",
            Self::Substitutes => "Subs",
            Self::Antisubstitutes => "Antisubs",
            Self::Variables => "Variables",
            Self::Pathdirs => "Pathdirs",
        }
    }

    pub fn key_hint(self) -> &'static str {
        match self {
            Self::Actions => "Trigger pattern (e.g. ^%0 hits you for %1)",
            Self::Aliases => "Alias or VK_* key (e.g. heal, VK_F1)",
            Self::Highlights => "Text pattern to highlight (e.g. DRAGON)",
            Self::Substitutes => "Pattern to replace (use '.' right side to gag)",
            Self::Antisubstitutes => "Pattern excluded from substitutes",
            Self::Variables => "Variable name (without $)",
            Self::Pathdirs => "Forward direction (e.g. n, nw, enter)",
        }
    }

    pub fn val_hint(self) -> &'static str {
        match self {
            Self::Actions => "Commands to execute (e.g. flee; say ouch %1)",
            Self::Aliases => "Command expansion (e.g. cast 'cure light' %0)",
            Self::Highlights => "Color or window code (e.g. yellow, b blue, 51)",
            Self::Substitutes => "Replacement text (or '.' to gag line)",
            Self::Antisubstitutes => "(Mirrors pattern)",
            Self::Variables => "Value or comma-separated list",
            Self::Pathdirs => "Reverse direction (e.g. s, se, out)",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct InspectorState {
    pub tab: InspectorTab,
    pub category: DefCategory,
    pub edit_common: bool,
    pub filter: String,
    pub edit_key: String,
    pub edit_val: String,
    pub edit_priority: String,
    pub selected_key: Option<String>,
    pub validation_error: Option<String>,

    // Live trigger tester sandbox
    pub test_line: String,

    // BPP Smart Client selected tab
    pub bpp_service_idx: usize,

    // Path save alias input
    pub savepath_alias: String,
}

/// Actions emitted from Inspector back to `WinTinApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectorAction {
    RunCommand(String),
    CloseDrawer,
}

/// Render the collapsible right-side Inspector Drawer.
pub fn show_inspector_drawer(
    ui: &mut Ui,
    engine: &mut WinTinEngine,
    state: &mut InspectorState,
    palette: &ThemePalette,
) -> Vec<InspectorAction> {
    let mut actions = Vec::new();

    // Header row with tab pills and close button.
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Inspector")
                .size(14.0)
                .strong()
                .color(palette.terminal_fg()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("×").on_hover_text("Close Inspector (Ctrl+D)").clicked() {
                actions.push(InspectorAction::CloseDrawer);
            }
        });
    });

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for (tab, label) in [
            (InspectorTab::Definitions, "Definitions"),
            (InspectorTab::SmartClient, "Smart Client"),
            (InspectorTab::DebugAndMap, "Debug & Map"),
            (InspectorTab::Path, "Path"),
        ] {
            let active = state.tab == tab;
            if ui.selectable_label(active, label).clicked() {
                state.tab = tab;
            }
        }
    });
    ui.separator();

    match state.tab {
        InspectorTab::Definitions => {
            ScrollArea::vertical()
                .id_salt("inspector_definitions_outer")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    show_definitions_tab(ui, engine, state, palette);
                });
        }
        InspectorTab::SmartClient => {
            show_smart_client_tab(ui, engine, state, palette, &mut actions);
        }
        InspectorTab::DebugAndMap => {
            show_debug_and_map_tab(ui, engine, palette, &mut actions);
        }
        InspectorTab::Path => {
            show_path_tab(ui, engine, state, palette, &mut actions);
        }
    }

    actions
}

fn show_definitions_tab(
    ui: &mut Ui,
    engine: &mut WinTinEngine,
    state: &mut InspectorState,
    palette: &ThemePalette,
) {
    // Scope selector: Active Session vs Common Lists.
    let target_ses = if state.edit_common {
        None
    } else {
        engine.active_session
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new("Scope:").small().color(palette.muted_fg()));
        let active_label = engine
            .active_session_name()
            .map(|n| format!("Session: {n}"))
            .unwrap_or_else(|| "No Active Session".to_string());
        if ui
            .add_enabled(
                engine.active_session.is_some(),
                egui::Button::selectable(!state.edit_common && engine.active_session.is_some(), active_label),
            )
            .clicked()
        {
            state.edit_common = false;
            state.selected_key = None;
        }
        if ui
            .selectable_label(state.edit_common || engine.active_session.is_none(), "Common Lists")
            .clicked()
        {
            state.edit_common = true;
            state.selected_key = None;
        }
    });

    ui.add_space(4.0);

    // Category selector pills with live item counts.
    ui.horizontal_wrapped(|ui| {
        for &cat in DefCategory::ALL {
            let count = category_list(engine, target_ses, cat).len();
            let active = state.category == cat;
            let text = if count > 0 {
                format!("{} ({count})", cat.label())
            } else {
                cat.label().to_string()
            };
            if ui.selectable_label(active, RichText::new(text).small()).clicked() {
                state.category = cat;
                state.selected_key = None;
                state.edit_key.clear();
                state.edit_val.clear();
                state.edit_priority.clear();
                state.validation_error = None;
            }
        }
    });

    ui.add_space(4.0);
    ui.add(
        egui::TextEdit::singleline(&mut state.filter)
            .id(egui::Id::unique("inspector_def_filter"))
            .desired_width(f32::INFINITY)
            .hint_text("Filter definitions..."),
    );

    ui.add_space(4.0);

    // List of matching entries.
    let filter_lo = state.filter.to_lowercase();
    let entries: Vec<(String, String, String)> = category_list(engine, target_ses, state.category)
        .iter()
        .filter(|n| {
            filter_lo.is_empty()
                || n.left.to_lowercase().contains(&filter_lo)
                || n.right.to_lowercase().contains(&filter_lo)
        })
        .map(|n| (n.left.clone(), n.right.clone(), n.pr.clone()))
        .collect();

    let list_h = 122.0f32;
    egui::Frame::new()
        .fill(palette.terminal_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("inspector_def_list")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("No definitions yet. Add one below or via #commands.")
                                .small()
                                .italics()
                                .color(palette.muted_fg()),
                        );
                    }
                    for (left, right, pr) in &entries {
                        let selected = state.selected_key.as_deref() == Some(left.as_str());
                        ui.horizontal(|ui| {
                            if state.category == DefCategory::Actions {
                                ui.label(
                                    RichText::new(format!("@{pr}"))
                                        .small()
                                        .monospace()
                                        .color(palette.warning()),
                                );
                            } else if state.category == DefCategory::Highlights {
                                let swatch = highlight_preview_color(right, palette);
                                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                ui.painter().rect_filled(r, CornerRadius::same(2), swatch);
                            }

                            let display = if state.category == DefCategory::Antisubstitutes {
                                left.clone()
                            } else {
                                format!("{left}  ->  {right}")
                            };
                            if ui
                                .selectable_label(selected, RichText::new(display).small().monospace())
                                .clicked()
                            {
                                state.selected_key = Some(left.clone());
                                state.edit_key = left.clone();
                                state.edit_val = right.clone();
                                state.edit_priority = if pr.is_empty() {
                                    "5".to_string()
                                } else {
                                    pr.clone()
                                };
                                state.validation_error = None;
                            }
                        });
                    }
                });
        });

    ui.add_space(6.0);

    // Inline Add / Update / Delete editor form.
    let lbl_key = ui.label(RichText::new("Key / Pattern").small().color(palette.muted_fg()));
    ui.add(
        egui::TextEdit::singleline(&mut state.edit_key)
            .id(egui::Id::unique("inspector_def_key"))
            .desired_width(f32::INFINITY)
            .hint_text(state.category.key_hint()),
    )
    .labelled_by(lbl_key.id);

    if state.category != DefCategory::Antisubstitutes {
        ui.add_space(3.0);
        let lbl_val = ui.label(RichText::new("Value / Command").small().color(palette.muted_fg()));
        ui.add(
            egui::TextEdit::multiline(&mut state.edit_val)
                .id(egui::Id::unique("inspector_def_val"))
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .hint_text(state.category.val_hint()),
        )
        .labelled_by(lbl_val.id);
    }

    if state.category == DefCategory::Actions {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let lbl = ui.label(RichText::new("Priority (0-9):").small().color(palette.muted_fg()));
            ui.add(
                egui::TextEdit::singleline(&mut state.edit_priority)
                    .id(egui::Id::unique("inspector_def_priority"))
                    .desired_width(44.0)
                    .hint_text("5"),
            )
            .labelled_by(lbl.id);
        });
    }

    if let Some(err) = &state.validation_error {
        ui.label(RichText::new(err).small().color(palette.danger()));
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let can_save = !state.edit_key.trim().is_empty()
            && (state.category == DefCategory::Antisubstitutes || !state.edit_val.trim().is_empty());
        let is_replace = state.selected_key.as_deref() == Some(state.edit_key.as_str());
        let btn_text = if is_replace { "Update" } else { "Add" };

        if ui.add_enabled(can_save, egui::Button::new(btn_text)).clicked() {
            let key = state.edit_key.trim().to_string();
            let val = if state.category == DefCategory::Antisubstitutes {
                key.clone()
            } else {
                state.edit_val.trim().to_string()
            };
            let pr = if state.category == DefCategory::Actions {
                let p = state.edit_priority.trim();
                if p.is_empty() { "5".to_string() } else { p.to_string() }
            } else {
                "0".to_string()
            };

            if state.category == DefCategory::Highlights && !is_valid_highlight_spec(&val) {
                state.validation_error =
                    Some("Invalid highlight color (use red, yellow, b blue, 1-32, or 50-69).".into());
            } else {
                let mode = if state.category == DefCategory::Actions {
                    ListMode::Priority
                } else {
                    ListMode::Alpha
                };
                category_list_mut(engine, target_ses, state.category).upsert(
                    key.clone(),
                    val,
                    pr,
                    mode,
                );
                state.selected_key = Some(key);
                state.validation_error = None;
            }
        }

        let can_delete = state.selected_key.is_some();
        if ui.add_enabled(can_delete, egui::Button::new("Delete")).clicked() {
            if let Some(k) = state.selected_key.take() {
                category_list_mut(engine, target_ses, state.category).delete_exact(&k);
                state.edit_key.clear();
                state.edit_val.clear();
            }
        }
    });

    ui.add_space(8.0);
    ui.separator();

    // Live Trigger Tester sandbox!
    let lbl_test = ui.label(
        RichText::new("Live Trigger & Highlight Tester")
            .small()
            .strong()
            .color(palette.terminal_fg()),
    );
    ui.add(
        egui::TextEdit::singleline(&mut state.test_line)
            .id(egui::Id::unique("inspector_test_line"))
            .desired_width(f32::INFINITY)
            .hint_text("Paste a sample MUD line to test matches..."),
    )
    .labelled_by(lbl_test.id);

    if !state.test_line.is_empty() {
        let elapsed = engine.elapsed_secs();
        let mut vars_copy = engine.list_vars(target_ses).clone();
        let actions_list = engine.list_actions(target_ses);
        let highs_list = engine.list_highs(target_ses);

        let mut matched_actions = Vec::new();
        for node in actions_list.iter() {
            let expanded = substitute_myvars_cow(&node.left, &mut vars_copy, elapsed);
            if let Some(caps) = test_action_pattern(&state.test_line, &expanded) {
                let mut av = ActionVars::default();
                apply_captures(&state.test_line, &expanded, &node.left, &caps, &mut av);
                let cap_summary: Vec<String> = caps
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| c.map(|_| format!("%{i}='{}'", av.vars[i])))
                    .collect();
                matched_actions.push((node.left.clone(), node.right.clone(), cap_summary.join(", ")));
            }
        }

        let mut matched_highs = Vec::new();
        for node in highs_list.iter() {
            let expanded = substitute_myvars_cow(&node.left, &mut vars_copy, elapsed);
            if test_action_pattern(&state.test_line, &expanded).is_some() {
                matched_highs.push((node.left.clone(), node.right.clone()));
            }
        }

        ui.add_space(3.0);
        if matched_actions.is_empty() && matched_highs.is_empty() {
            ui.label(
                RichText::new("No active triggers or highlights matched.")
                    .small()
                    .color(palette.muted_fg()),
            );
        } else {
            for (pat, cmd, caps) in matched_actions {
                ui.label(
                    RichText::new(format!("Action: {{{pat}}} -> {cmd}"))
                        .small()
                        .color(palette.success()),
                );
                if !caps.is_empty() {
                    ui.label(
                        RichText::new(format!("  Captures: {caps}"))
                            .small()
                            .monospace()
                            .color(palette.muted_fg()),
                    );
                }
            }
            for (pat, col) in matched_highs {
                ui.label(
                    RichText::new(format!("Highlight ({col}): {{{pat}}}"))
                        .small()
                        .color(palette.accent()),
                );
            }
        }
    }
}

fn show_smart_client_tab(
    ui: &mut Ui,
    engine: &WinTinEngine,
    state: &mut InspectorState,
    palette: &ThemePalette,
    actions: &mut Vec<InspectorAction>,
) {
    ui.horizontal(|ui| {
        let bpp_label = if engine.config.bpp_mode {
            "BPP Mode: ON"
        } else {
            "BPP Mode: OFF"
        };
        if ui.button(bpp_label).clicked() {
            actions.push(InspectorAction::RunCommand("#bpp".to_string()));
        }
    });
    ui.add_space(4.0);

    let Some(ses) = engine.active_session() else {
        ui.label(
            RichText::new("Connect to a BPP-enabled MUD (or launch Demo MUD and type #bpp then bpp).")
                .small()
                .color(palette.muted_fg()),
        );
        return;
    };

    if ses.bpp.services.is_empty() {
        ui.label(
            RichText::new("No BPP Smart Client services received yet.")
                .small()
                .color(palette.muted_fg()),
        );
        return;
    }

    if state.bpp_service_idx >= ses.bpp.services.len() {
        state.bpp_service_idx = 0;
    }

    ui.horizontal_wrapped(|ui| {
        for (idx, svc) in ses.bpp.services.iter().enumerate() {
            if ui
                .selectable_label(state.bpp_service_idx == idx, &svc.name)
                .clicked()
            {
                state.bpp_service_idx = idx;
            }
        }
    });
    ui.separator();

    let svc = &ses.bpp.services[state.bpp_service_idx];
    ScrollArea::vertical()
        .id_salt("inspector_bpp_items")
        .show(ui, |ui| {
            for (item_idx, item) in svc.contents.iter().enumerate() {
                let card_w = (ui.available_width() - 4.0).max(120.0);
                egui::Frame::new()
                    .fill(palette.surface_bg())
                    .stroke(Stroke::new(1.0, palette.border()))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(card_w - 16.0);
                        ui.label(RichText::new(&item.description).strong());
                        let cmds = svc.commands_for_item(item_idx);
                        if !cmds.is_empty() {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                for (_, cmd) in cmds {
                                    if ui.small_button(&cmd.name).clicked() {
                                        let formatted =
                                            cmd.format(&item.reference, &item.description);
                                        actions.push(InspectorAction::RunCommand(formatted));
                                    }
                                }
                            });
                        }
                    });
                ui.add_space(4.0);
            }
        });
}

fn show_debug_and_map_tab(
    ui: &mut Ui,
    engine: &mut WinTinEngine,
    palette: &ThemePalette,
    actions: &mut Vec<InspectorAction>,
) {
    ui.horizontal(|ui| {
        let echo_lbl = if engine.config.echo {
            "Echo Trace: ON"
        } else {
            "Echo Trace: OFF"
        };
        if ui.small_button(echo_lbl).clicked() {
            actions.push(InspectorAction::RunCommand("#echo".to_string()));
        }
        if ui.small_button("Clear Debug").clicked() {
            engine.windows[WIN_DEBUG].buffer.clear();
        }
    });
    ui.add_space(4.0);

    ui.label(RichText::new("Debug Output").small().strong());
    let dbg_h = (ui.available_height() * 0.45).clamp(100.0, 260.0);
    egui::Frame::new()
        .fill(palette.terminal_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("inspector_debug_scroll")
                .max_height(dbg_h)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for line in engine.windows[WIN_DEBUG].buffer.lines() {
                        if !line.plain.is_empty() {
                            ui.label(
                                RichText::new(&line.plain)
                                    .small()
                                    .monospace()
                                    .color(palette.muted_fg()),
                            );
                        }
                    }
                });
        });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Safe #winmap Log").small().strong());
        let map_lbl = if engine.mapper.active {
            "Stop Map"
        } else {
            "Start Map"
        };
        if ui.small_button(map_lbl).clicked() {
            let cmd = if engine.mapper.active {
                "#winmap stop"
            } else {
                "#winmap start"
            };
            actions.push(InspectorAction::RunCommand(cmd.to_string()));
        }
        if ui.small_button("Clear").clicked() {
            engine.mapper.events.clear();
        }
    });
    ui.add_space(4.0);

    egui::Frame::new()
        .fill(palette.terminal_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("inspector_map_scroll")
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if engine.mapper.events.is_empty() {
                        ui.label(
                            RichText::new("No #winmap events recorded yet.")
                                .small()
                                .italics()
                                .color(palette.muted_fg()),
                        );
                    }
                    for ev in &engine.mapper.events {
                        ui.label(
                            RichText::new(&ev.command)
                                .small()
                                .monospace()
                                .color(palette.accent()),
                        );
                    }
                });
        });
}

fn show_path_tab(
    ui: &mut Ui,
    engine: &WinTinEngine,
    state: &mut InspectorState,
    palette: &ThemePalette,
    actions: &mut Vec<InspectorAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if ui.button("Mark (#mark)").clicked() {
            actions.push(InspectorAction::RunCommand("#mark".to_string()));
        }
        if ui.button("Return (#return)").clicked() {
            actions.push(InspectorAction::RunCommand("#return".to_string()));
        }
        if ui.button("Forget (#unpath)").clicked() {
            actions.push(InspectorAction::RunCommand("#unpath".to_string()));
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.savepath_alias)
                .id(egui::Id::unique("inspector_savepath_alias"))
                .desired_width(140.0)
                .hint_text("Alias name..."),
        );
        let can_save = !state.savepath_alias.trim().is_empty();
        if ui
            .add_enabled(can_save, egui::Button::new("Save Path"))
            .clicked()
        {
            let name = state.savepath_alias.trim().to_string();
            actions.push(InspectorAction::RunCommand(format!("#savepath {{{name}}}")));
            state.savepath_alias.clear();
        }
    });

    ui.add_space(6.0);
    let Some(ses) = engine.active_session() else {
        ui.label(RichText::new("No active session.").small().color(palette.muted_fg()));
        return;
    };

    ui.label(
        RichText::new(format!("Recorded Steps ({}):", ses.path.len()))
            .small()
            .strong(),
    );
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(palette.terminal_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            if ses.path.is_empty() {
                ui.label(
                    RichText::new("Define #pathdir {n} {s} and walk to record a path.")
                        .small()
                        .italics()
                        .color(palette.muted_fg()),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (idx, step) in ses.path.iter().enumerate() {
                        egui::Frame::new()
                            .fill(palette.elevated_bg())
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{}. {}", idx + 1, step.left))
                                        .small()
                                        .monospace(),
                                );
                            });
                    }
                });
            }
        });
}

fn category_list(
    engine: &WinTinEngine,
    ses_idx: Option<usize>,
    cat: DefCategory,
) -> &wintin_core::TinList {
    match cat {
        DefCategory::Actions => engine.list_actions(ses_idx),
        DefCategory::Aliases => engine.list_aliases(ses_idx),
        DefCategory::Highlights => engine.list_highs(ses_idx),
        DefCategory::Substitutes => engine.list_subs(ses_idx),
        DefCategory::Antisubstitutes => engine.list_antisubs(ses_idx),
        DefCategory::Variables => engine.list_vars(ses_idx),
        DefCategory::Pathdirs => engine.list_pathdirs(ses_idx),
    }
}

fn category_list_mut(
    engine: &mut WinTinEngine,
    ses_idx: Option<usize>,
    cat: DefCategory,
) -> &mut wintin_core::TinList {
    match cat {
        DefCategory::Actions => engine.list_actions_mut(ses_idx),
        DefCategory::Aliases => engine.list_aliases_mut(ses_idx),
        DefCategory::Highlights => engine.list_highs_mut(ses_idx),
        DefCategory::Substitutes => engine.list_subs_mut(ses_idx),
        DefCategory::Antisubstitutes => engine.list_antisubs_mut(ses_idx),
        DefCategory::Variables => engine.list_vars_mut(ses_idx),
        DefCategory::Pathdirs => engine.list_pathdirs_mut(ses_idx),
    }
}

fn highlight_preview_color(spec: &str, palette: &ThemePalette) -> Color32 {
    let first = spec.split(',').next().unwrap_or("").trim().to_ascii_lowercase();
    let idx = if first.starts_with("red") {
        Some((1, false))
    } else if first.starts_with("light red") {
        Some((1, true))
    } else if first.starts_with("green") {
        Some((2, false))
    } else if first.starts_with("light green") {
        Some((2, true))
    } else if first.starts_with("brown") {
        Some((3, false))
    } else if first.starts_with("yellow") {
        Some((3, true))
    } else if first.starts_with("blue") {
        Some((4, false))
    } else if first.starts_with("light blue") {
        Some((4, true))
    } else if first.starts_with("magenta") {
        Some((5, false))
    } else if first.starts_with("light magenta") {
        Some((5, true))
    } else if first.starts_with("cyan") {
        Some((6, false))
    } else if first.starts_with("light cyan") {
        Some((6, true))
    } else if first.starts_with("white") {
        Some((7, true))
    } else if first.starts_with("grey") {
        Some((7, false))
    } else {
        None
    };

    match idx {
        Some((i, true)) => ThemePalette::rgb(palette.ansi_bright[i]),
        Some((i, false)) => ThemePalette::rgb(palette.ansi_normal[i]),
        None => palette.accent(),
    }
}
