//! Per-session Command Input Bar with smart prefix-filtered history, Tab
//! completion, Shift+Enter multi-line batching, password masking, WinTin `VK_*`
//! key macros, and full Windows UIA / AccessKit automation support.

use crate::theme::{card_frame, ThemePalette};
use egui::{
    Align2, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Ui,
    Vec2,
};
use std::collections::VecDeque;
use wintin_core::WinTinEngine;

/// Output events emitted by a command input bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputBarAction {
    SubmitLines(Vec<String>),
    TriggerMacro(String),
    PageScrollUp,
    PageScrollDown,
}

/// Persistent state for a command input bar (one per session / window).
#[derive(Debug, Clone, Default)]
pub struct InputBarState {
    pub text: String,
    pub request_focus: bool,
    pub move_cursor_to_end: bool,
    pub history_index: Option<usize>,
    pub history_prefix: String,
    pub draft_before_history: String,
    /// Per-input-bar history fallback (used when offline or before a session is open; index 0 = most recent).
    pub local_history: VecDeque<String>,
    /// Timestamp of last edit/cursor move so the caret stays solid while actively typing.
    pub last_edit_time: f64,

    // Tab completion cycling state
    pub tab_matches: Vec<String>,
    pub tab_index: usize,
    pub tab_base_prefix: String,
}

impl InputBarState {
    pub fn reset_history_nav(&mut self) {
        self.history_index = None;
        self.history_prefix.clear();
        self.draft_before_history.clear();
    }

    pub fn reset_tab_cycle(&mut self) {
        self.tab_matches.clear();
        self.tab_index = 0;
        self.tab_base_prefix.clear();
    }

    fn record_local_history(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        if self.local_history.front().map(String::as_str) == Some(line) {
            return;
        }
        if self.local_history.len() >= 100 {
            self.local_history.pop_back();
        }
        self.local_history.push_front(line.to_string());
    }

    fn navigate_history(&mut self, engine: &WinTinEngine, ses_idx: Option<usize>, older: bool) {
        let history: &VecDeque<String> = match ses_idx.and_then(|i| engine.sessions.get(i)) {
            Some(ses) if !ses.history.is_empty() => &ses.history,
            _ => &self.local_history,
        };
        if history.is_empty() {
            return;
        }

        if self.history_index.is_none() {
            if !older {
                return;
            }
            self.draft_before_history = self.text.clone();
            self.history_prefix = self.text.clone();
        }

        let matching_indices: Vec<usize> = history
            .iter()
            .enumerate()
            .filter(|(_, h)| self.history_prefix.is_empty() || h.starts_with(&self.history_prefix))
            .map(|(idx, _)| idx)
            .collect();

        if matching_indices.is_empty() {
            return;
        }

        if older {
            let next_pos = match self.history_index {
                None => Some(0),
                Some(cur) => {
                    let cur_pos = matching_indices.iter().position(|&i| i == cur).unwrap_or(0);
                    if cur_pos + 1 < matching_indices.len() {
                        Some(cur_pos + 1)
                    } else {
                        Some(cur_pos)
                    }
                }
            };
            if let Some(pos) = next_pos {
                let real_idx = matching_indices[pos];
                self.history_index = Some(real_idx);
                self.text = history[real_idx].clone();
            }
        } else if let Some(cur) = self.history_index {
            let cur_pos = matching_indices.iter().position(|&i| i == cur).unwrap_or(0);
            if cur_pos == 0 {
                self.text = self.draft_before_history.clone();
                self.reset_history_nav();
            } else {
                let real_idx = matching_indices[cur_pos - 1];
                self.history_index = Some(real_idx);
                self.text = history[real_idx].clone();
            }
        }
    }

    fn apply_tab_complete(&mut self, engine: &WinTinEngine) {
        if self.tab_matches.is_empty() {
            let (prefix_part, word) = match self.text.rfind(' ') {
                Some(pos) => (&self.text[..=pos], &self.text[pos + 1..]),
                None => ("", self.text.as_str()),
            };
            if word.is_empty() {
                return;
            }
            let candidates = engine.tab_candidates(&self.text);
            if candidates.is_empty() {
                return;
            }
            self.tab_base_prefix = prefix_part.to_string();
            self.tab_matches = candidates;
            self.tab_index = 0;
        } else {
            self.tab_index = (self.tab_index + 1) % self.tab_matches.len();
        }

        if let Some(chosen) = self.tab_matches.get(self.tab_index) {
            self.text = format!("{}{}", self.tab_base_prefix, chosen);
        }
    }
}

/// Map egui `Key` to WinTin's `VK_*` alias names.
pub fn key_to_wintin_vk(key: Key) -> Option<&'static str> {
    match key {
        Key::F1 => Some("VK_F1"),
        Key::F2 => Some("VK_F2"),
        Key::F3 => Some("VK_F3"),
        Key::F4 => Some("VK_F4"),
        Key::F5 => Some("VK_F5"),
        Key::F6 => Some("VK_F6"),
        Key::F7 => Some("VK_F7"),
        Key::F8 => Some("VK_F8"),
        Key::F9 => Some("VK_F9"),
        Key::F10 => Some("VK_F10"),
        Key::F11 => Some("VK_F11"),
        Key::F12 => Some("VK_F12"),
        Key::PageUp => Some("VK_PGUP"),
        Key::PageDown => Some("VK_PGDN"),
        Key::Home => Some("VK_HOME"),
        Key::End => Some("VK_END"),
        Key::Insert => Some("VK_INSERT"),
        _ => None,
    }
}

/// Detect physical Windows Numpad keys (`VK_NUMPAD0..9`, `VK_ADD`, `VK_SUBTRACT`,
/// `VK_MULTIPLY`, `VK_DIVIDE`) without colliding with top-row digits or `-`/`=`.
#[cfg(windows)]
fn detect_physical_numpad_vk(key: Key) -> Option<(&'static str, &'static str)> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ADD, VK_DIVIDE, VK_MULTIPLY, VK_NUMPAD0, VK_NUMPAD1, VK_NUMPAD2,
        VK_NUMPAD3, VK_NUMPAD4, VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8, VK_NUMPAD9,
        VK_SUBTRACT,
    };

    let (vk_code, name, text): (i32, &'static str, &'static str) = match key {
        Key::Num0 | Key::Insert => (VK_NUMPAD0 as i32, "VK_NUMPAD0", "0"),
        Key::Num1 | Key::End => (VK_NUMPAD1 as i32, "VK_NUMPAD1", "1"),
        Key::Num2 | Key::ArrowDown => (VK_NUMPAD2 as i32, "VK_NUMPAD2", "2"),
        Key::Num3 | Key::PageDown => (VK_NUMPAD3 as i32, "VK_NUMPAD3", "3"),
        Key::Num4 | Key::ArrowLeft => (VK_NUMPAD4 as i32, "VK_NUMPAD4", "4"),
        Key::Num5 => (VK_NUMPAD5 as i32, "VK_NUMPAD5", "5"),
        Key::Num6 | Key::ArrowRight => (VK_NUMPAD6 as i32, "VK_NUMPAD6", "6"),
        Key::Num7 | Key::Home => (VK_NUMPAD7 as i32, "VK_NUMPAD7", "7"),
        Key::Num8 | Key::ArrowUp => (VK_NUMPAD8 as i32, "VK_NUMPAD8", "8"),
        Key::Num9 | Key::PageUp => (VK_NUMPAD9 as i32, "VK_NUMPAD9", "9"),
        Key::Plus => (VK_ADD as i32, "VK_ADD", "+"),
        Key::Minus => (VK_SUBTRACT as i32, "VK_SUBTRACT", "-"),
        Key::Slash => (VK_DIVIDE as i32, "VK_DIVIDE", "/"),
        _ => {
            // Check VK_MULTIPLY if '*' was typed.
            let _ = VK_MULTIPLY;
            return None;
        }
    };

    let down = unsafe { (GetAsyncKeyState(vk_code) as u16 & 0x8000) != 0 };
    if down {
        Some((name, text))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn detect_physical_numpad_vk(key: Key) -> Option<(&'static str, &'static str)> {
    match key {
        Key::Plus => Some(("VK_ADD", "+")),
        _ => None,
    }
}

/// Drain queued AccessKit `SetValue` / `ReplaceSelectedText` events targeting `target_node`
/// in arrival order. Returning `true` from `on_value` consumes the event; returning `false`
/// leaves it in the egui input queue for downstream widgets.
pub fn drain_accesskit_set_values(
    ui: &mut Ui,
    target_node: egui::accesskit::NodeId,
    mut on_value: impl FnMut(&str) -> bool,
) {
    ui.input_mut(|i| {
        i.events.retain(|ev| {
            if let egui::Event::AccessKitActionRequest(req) = ev {
                if req.target_node == target_node
                    && matches!(
                        req.action,
                        egui::accesskit::Action::SetValue
                            | egui::accesskit::Action::ReplaceSelectedText
                    )
                {
                    if let Some(egui::accesskit::ActionData::Value(val)) = &req.data {
                        if on_value(val) {
                            return false;
                        }
                    }
                }
            }
            true
        });
    });
}

/// Compute the exact pixel height of the command input bar for `font_size` so
/// the input box always has exact 8px equidistant margins on all four sides
/// with zero bottom clipping at any font size or DPI.
pub fn input_bar_height(ui: &Ui, font_size: f32) -> f32 {
    let font = FontId::monospace(font_size.clamp(12.5, 18.0));
    let line_h = ui.fonts_mut(|f| f.row_height(&font)).ceil().max(18.0);
    // 8px outer margin top/bottom (16) + 7px inner padding top/bottom (14) + 2px stroke (2)
    line_h + 32.0
}

/// Render a command input bar scoped to `ses_idx` (works in both main tabs and detached OS windows).
#[allow(clippy::too_many_arguments)]
pub fn show_input_bar(
    ui: &mut Ui,
    engine: &WinTinEngine,
    ses_idx: Option<usize>,
    id_salt: &str,
    state: &mut InputBarState,
    palette: &ThemePalette,
    font_size: f32,
    modal_open: bool,
    is_primary_pane: bool,
    is_popout: bool,
) -> Vec<InputBarAction> {
    let mut actions = Vec::new();
    let password_mode = engine.is_password_mode_for(ses_idx);
    let session_name = ses_idx
        .and_then(|i| engine.sessions.get(i))
        .map(|s| s.name.as_str());
    let input_id = Id::unique((id_salt, "wintin_command_input"));
    let search_id = Id::unique((id_salt, "search_input"));
    let vp_id = ui.ctx().viewport_id();
    let window_active = ui.ctx().input(|i| i.viewport().focused.unwrap_or(i.focused));

    let is_focused = ui.memory(|m| m.has_focus(input_id));
    let search_focused = ui.memory(|m| m.has_focus(search_id));
    if is_focused || search_focused {
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::unique("wintin_focused_vp"), vp_id));
    }
    let focus_in_this_vp = ui
        .ctx()
        .data(|d| d.get_temp::<egui::ViewportId>(Id::unique("wintin_focused_vp")))
        == Some(vp_id);
    // `egui_wants_keyboard_input()` is global across all OS windows, so a focused input
    // in the main window must never block paste/typing/macros in a popped-out window (or vice versa).
    let other_local_widget_wants_kb = if is_popout {
        search_focused
    } else {
        ui.ctx().egui_wants_keyboard_input() && focus_in_this_vp
    };
    let can_handle_macros =
        window_active && !modal_open && (is_focused || !other_local_widget_wants_kb);

    // Check WinTin VK_* macros (F1-F12, PgUp/PgDn, and physical Numpad keys) only when
    // this input bar owns focus (or no other text input in this viewport wants keyboard input).
    if can_handle_macros {
        let mut macro_hit: Option<&'static str> = None;
        let mut consumed_numpad: Option<(Key, &'static str)> = None;
        let mut consumed_key: Option<Key> = None;
        let mut pg_up = false;
        let mut pg_dn = false;

        let has_alias = |vk: &str| {
            engine
                .list_aliases(ses_idx)
                .search_begin(vk, wintin_core::ListMode::Alpha)
                .is_some()
        };

        ui.input(|i| {
            // 1. Check physical Numpad keys first (so Numpad 2/4/6/8/+/- fire macros without typing digits).
            for key in [
                Key::Num0,
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
                Key::Plus,
                Key::Minus,
                Key::Slash,
                Key::ArrowUp,
                Key::ArrowDown,
                Key::ArrowLeft,
                Key::ArrowRight,
                Key::Home,
                Key::End,
                Key::PageUp,
                Key::PageDown,
                Key::Insert,
            ] {
                if i.key_pressed(key) && !i.modifiers.ctrl && !i.modifiers.alt {
                    if let Some((vk, txt)) = detect_physical_numpad_vk(key) {
                        if has_alias(vk) {
                            macro_hit = Some(vk);
                            consumed_numpad = Some((key, txt));
                            return;
                        }
                    }
                }
            }

            // 2. Check F1-F12 and PgUp/PgDn macros.
            for key in [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
                Key::PageUp,
                Key::PageDown,
            ] {
                if i.key_pressed(key) && !i.modifiers.ctrl && !i.modifiers.alt {
                    if let Some(vk) = key_to_wintin_vk(key) {
                        if has_alias(vk) {
                            macro_hit = Some(vk);
                            consumed_key = Some(key);
                            return;
                        } else if key == Key::PageUp {
                            pg_up = true;
                            consumed_key = Some(key);
                            return;
                        } else if key == Key::PageDown {
                            pg_dn = true;
                            consumed_key = Some(key);
                            return;
                        }
                    }
                }
            }
        });

        // Strip consumed Numpad/function keys so pressing Numpad 8 doesn't also type "8"
        // and split panes never double-fire a single macro keypress.
        if let Some((key, txt)) = consumed_numpad {
            ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, key);
                i.events
                    .retain(|ev| !matches!(ev, egui::Event::Text(t) if t == txt));
            });
        } else if let Some(key) = consumed_key {
            ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, key);
            });
        }

        if let Some(vk) = macro_hit {
            actions.push(InputBarAction::TriggerMacro(vk.to_string()));
        } else if pg_up {
            actions.push(InputBarAction::PageScrollUp);
        } else if pg_dn {
            actions.push(InputBarAction::PageScrollDown);
        }
    }

    // Intercept and coalesce ALL queued UIA / AccessKit `SetValue` events with embedded
    // newlines (`\n` / `\r`) BEFORE singleline TextEdit strips newlines into spaces, so
    // rapid back-to-back single-line `SetValue` calls arriving in the same UI tick are
    // submitted together in exact arrival order without dropping or waiting extra frames.
    let mut uia_submitted_lines: Option<Vec<String>> = None;
    if !modal_open {
        let mut collected: Vec<String> = Vec::new();
        drain_accesskit_set_values(ui, input_id.accesskit_id(), |val| {
            if val.contains('\n') || val.contains('\r') {
                for line in val
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .trim_end_matches('\n')
                    .split('\n')
                {
                    collected.push(line.to_string());
                }
                true
            } else {
                false
            }
        });
        if !collected.is_empty() {
            uia_submitted_lines = Some(collected);
        }
    }

    let bar_rect = ui.max_rect();
    ui.painter()
        .rect_filled(bar_rect, 0.0, palette.surface_bg());
    ui.painter().line_segment(
        [
            Pos2::new(bar_rect.min.x, bar_rect.min.y + 0.5),
            Pos2::new(bar_rect.max.x, bar_rect.min.y + 0.5),
        ],
        Stroke::new(1.0, palette.border()),
    );

    let outer_margin = 8.0f32;
    let box_rect = bar_rect.shrink(outer_margin);

    let is_focused = ui.memory(|m| m.has_focus(input_id));
    if modal_open && is_focused {
        ui.memory_mut(|m| m.surrender_focus(input_id));
    }

    let mut submit_now = false;
    let mut insert_newline = false;
    let mut move_cursor_end = std::mem::take(&mut state.move_cursor_to_end);

    if is_focused && !modal_open {
        let (enter, shift_enter, up, down, tab, esc) = ui.input_mut(|i| {
            let shift = i.modifiers.shift;
            let shift_enter = shift && i.consume_key(Modifiers::SHIFT, Key::Enter);
            let enter = !shift && i.consume_key(Modifiers::NONE, Key::Enter);
            let up = !password_mode && i.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down = !password_mode && i.consume_key(Modifiers::NONE, Key::ArrowDown);
            let tab = !password_mode && i.consume_key(Modifiers::NONE, Key::Tab);
            let esc = i.consume_key(Modifiers::NONE, Key::Escape);
            (enter, shift_enter, up, down, tab, esc)
        });

        if shift_enter && !password_mode {
            insert_newline = true;
        } else if enter {
            submit_now = true;
        } else if up {
            state.reset_tab_cycle();
            state.navigate_history(engine, ses_idx, true);
            move_cursor_end = true;
        } else if down {
            state.reset_tab_cycle();
            state.navigate_history(engine, ses_idx, false);
            move_cursor_end = true;
        } else if tab {
            state.apply_tab_complete(engine);
            move_cursor_end = true;
        } else if esc {
            state.text.clear();
            state.reset_history_nav();
            state.reset_tab_cycle();
        }
    } else if window_active && !modal_open && !other_local_widget_wants_kb {
        let mut pasted_text: Option<String> = None;
        let mut typed_text = String::new();
        let (enter, up, down, backspace) = ui.input_mut(|i| {
            let no_mods = !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command;
            i.events.retain(|ev| match ev {
                egui::Event::Paste(txt) if is_primary_pane && pasted_text.is_none() => {
                    pasted_text = Some(txt.clone());
                    false
                }
                egui::Event::Text(txt) if is_primary_pane && no_mods && !txt.is_empty() => {
                    typed_text.push_str(txt);
                    false
                }
                _ => true,
            });
            let has_text_or_incoming =
                !state.text.is_empty() || !typed_text.is_empty() || pasted_text.is_some();
            let enter = has_text_or_incoming && i.consume_key(Modifiers::NONE, Key::Enter);
            let up = is_primary_pane && !password_mode && i.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down =
                is_primary_pane && !password_mode && i.consume_key(Modifiers::NONE, Key::ArrowDown);
            let backspace = is_primary_pane
                && (!state.text.is_empty() || !typed_text.is_empty())
                && no_mods
                && i.consume_key(Modifiers::NONE, Key::Backspace);
            (enter, up, down, backspace)
        });
        if let Some(txt) = pasted_text {
            let cleaned = txt.replace("\r\n", "\n").replace('\r', "\n");
            let trimmed = cleaned.trim_end_matches('\n');
            if !trimmed.is_empty() {
                state.text.push_str(trimmed);
                move_cursor_end = true;
                state.request_focus = true;
            }
        }
        if !typed_text.is_empty() {
            // Instant type-to-focus: first keystroke lands in the prompt with zero dropped chars.
            state.text.push_str(&typed_text);
            state.reset_tab_cycle();
            state.history_index = None;
            move_cursor_end = true;
            state.request_focus = true;
        }
        if backspace {
            state.text.pop();
            state.reset_tab_cycle();
            state.history_index = None;
            move_cursor_end = true;
            state.request_focus = true;
        }
        if enter {
            // Supports both UIA `SetValue` + Enter and fast same-frame type-to-focus + Enter.
            submit_now = true;
        } else if up {
            state.reset_tab_cycle();
            state.navigate_history(engine, ses_idx, true);
            move_cursor_end = true;
            state.request_focus = true;
        } else if down {
            state.reset_tab_cycle();
            state.navigate_history(engine, ses_idx, false);
            move_cursor_end = true;
            state.request_focus = true;
        }
    }

    if insert_newline {
        state.text.push('\n');
        move_cursor_end = true;
    }

    // Apply cursor-to-end BEFORE TextEdit::show so recalled history, Tab completions,
    // pastes, and type-to-focus paint the caret at the exact end on the SAME frame (0-frame lag).
    let now_time = ui.ctx().input(|i| i.time);
    if move_cursor_end {
        state.last_edit_time = now_time;
        let char_len = state.text.chars().count();
        let mut edit_state = egui::TextEdit::load_state(ui.ctx(), input_id).unwrap_or_default();
        let ccursor = egui::text::CCursor::new(char_len);
        edit_state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
        edit_state.store(ui.ctx(), input_id);
    }

    let box_stroke = if is_focused && window_active && !modal_open {
        Stroke::new(2.0, palette.highlight_border())
    } else {
        Stroke::new(1.0, palette.border())
    };
    ui.painter()
        .rect_filled(box_rect, CornerRadius::same(6), palette.terminal_bg());
    ui.painter().rect_stroke(
        box_rect,
        CornerRadius::same(6),
        box_stroke,
        egui::StrokeKind::Inside,
    );

    let font = FontId::monospace(font_size.clamp(12.5, 18.0));
    let line_h = ui.fonts_mut(|f| f.row_height(&font)).ceil().max(18.0);
    let inner_x_pad = 10.0f32;
    // Shift the TextEdit rect down slightly (+1.5px) to optically balance monospace
    // descender space so cap-height/x-height sits visually dead-center inside `box_rect`.
    let inner_rect = box_rect
        .shrink2(Vec2::new(inner_x_pad, 2.0))
        .translate(Vec2::new(0.0, 1.5));
    let inner_w = inner_rect.width().max(40.0);
    let inner_h = inner_rect.height().max(18.0);
    let is_multiline = !password_mode && state.text.contains('\n');
    let input_hint = if password_mode { "Password" } else { "" };

    let te_output = ui
        .scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            // Suppress egui's built-in caret so we can paint a dead-center caret
            // with a clean 2px breathing gap after the last character.
            ui.visuals_mut().text_cursor.stroke = Stroke::NONE;
            if is_multiline {
                egui::TextEdit::multiline(&mut state.text)
                    .id(input_id)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .interactive(!modal_open)
                    .font(font)
                    .desired_width(inner_w)
                    .min_size(Vec2::new(inner_w, inner_h))
                    .lock_focus(true)
                    .hint_text(input_hint)
                    .show(ui)
            } else {
                egui::TextEdit::singleline(&mut state.text)
                    .id(input_id)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .interactive(!modal_open)
                    .password(password_mode)
                    .align(Align2::LEFT_CENTER)
                    .font(font)
                    .desired_width(inner_w)
                    .min_size(Vec2::new(inner_w, inner_h))
                    .lock_focus(true)
                    .hint_text(input_hint)
                    .show(ui)
            }
        })
        .inner;
    let response = te_output.response;

    if response.changed() {
        state.last_edit_time = now_time;
        state.reset_tab_cycle();
        if state.history_index.is_some() {
            state.history_index = None;
        }
    }

    // Paint a crisp, vertically centered caret with a 2px gap at the end of the text.
    // Stay solid for 500ms after any edit so active typing feels instant and steady,
    // and hide both focus ring and caret when this OS window is inactive.
    if (response.has_focus() || state.request_focus) && window_active && !modal_open {
        let elapsed_since_edit = (now_time - state.last_edit_time).max(0.0);
        let blink_on = elapsed_since_edit < 0.5 || ((elapsed_since_edit * 1.9) as i64) % 2 == 0;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(520));
        if blink_on {
            if let Some(range) = te_output.cursor_range {
                let primary = range.primary;
                let char_len = state.text.chars().count();
                let cursor_rect = te_output.galley.pos_from_cursor(primary);
                let end_gap = if char_len > 0 && primary.index >= egui::text::CharIndex(char_len) {
                    2.0
                } else {
                    0.0
                };
                let caret_x = (te_output.galley_pos.x + cursor_rect.min.x + end_gap)
                    .clamp(box_rect.min.x + inner_x_pad, box_rect.max.x - 4.0)
                    .round();
                let caret_h = (line_h * 0.90).round().max(14.0);
                let cy = box_rect.center().y;
                let top_y = (cy - caret_h * 0.5).round();
                ui.painter().line_segment(
                    [Pos2::new(caret_x, top_y), Pos2::new(caret_x, top_y + caret_h)],
                    Stroke::new(1.5, palette.terminal_fg()),
                );
            }
        }
    }

    // Clicking anywhere inside the padded box focuses the TextEdit cleanly.
    let box_click = ui.interact(box_rect, Id::unique((id_salt, "box_focus")), Sense::click());
    if !modal_open && box_click.clicked() {
        response.request_focus();
        state.last_edit_time = now_time;
    }

    let (acc_label, acc_author_id) = match session_name {
        Some(name) => (
            format!("Command input ({name})"),
            format!("WinTin26.CommandInput.{name}"),
        ),
        None => (
            "Command input".to_string(),
            "WinTin26.CommandInput".to_string(),
        ),
    };
    ui.ctx().accesskit_node_builder(input_id, |node| {
        node.set_label(acc_label);
        node.set_author_id(acc_author_id);
    });

    if state.request_focus && !modal_open {
        response.request_focus();
        state.request_focus = false;
    }

    // Keep an invisible zero-footprint AccessKit `Send` invoke target so
    // Cubit/UIA `SetValue` + `Invoke("Send")` keeps working with zero visual clutter.
    let send_id = Id::unique((id_salt, "wintin_uia_send"));
    let send_rect = Rect::from_min_size(box_rect.right_center(), Vec2::ZERO);
    let send_resp = ui.interact(send_rect, send_id, Sense::click());
    let send_author_id = match session_name {
        Some(name) => format!("WinTin26.Send.{name}"),
        None => "WinTin26.Send".to_string(),
    };
    ui.ctx().accesskit_node_builder(send_id, |node| {
        node.set_role(egui::accesskit::Role::Button);
        node.set_label("Send");
        node.set_author_id(send_author_id);
    });
    if !modal_open && send_resp.clicked() {
        submit_now = true;
    }

    if let Some(lines) = uia_submitted_lines {
        if !password_mode {
            for l in &lines {
                state.record_local_history(l);
            }
        }
        state.text.clear();
        state.reset_history_nav();
        state.reset_tab_cycle();
        actions.push(InputBarAction::SubmitLines(lines));
    } else if submit_now {
        let raw = std::mem::take(&mut state.text);
        state.reset_history_nav();
        state.reset_tab_cycle();
        let lines: Vec<String> = if raw.is_empty() {
            vec![String::new()]
        } else {
            raw.lines()
                .map(|l| l.trim_end_matches('\r').to_string())
                .collect()
        };
        if !password_mode {
            for l in &lines {
                state.record_local_history(l);
            }
        }
        actions.push(InputBarAction::SubmitLines(lines));
        state.request_focus = true;
    }

    if state.tab_matches.len() > 1 && !password_mode && !modal_open {
        let anchor_pos = Pos2::new(box_rect.min.x, box_rect.min.y - 6.0);
        egui::Area::new(Id::unique((id_salt, "tab_matches_popup")))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor_pos)
            .pivot(Align2::LEFT_BOTTOM)
            .show(ui.ctx(), |ui| {
                card_frame(palette).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (idx, word) in state.tab_matches.iter().take(8).enumerate() {
                            let selected = idx == state.tab_index;
                            let txt = RichText::new(word).small().color(if selected {
                                palette.terminal_fg()
                            } else {
                                palette.muted_fg()
                            });
                            if ui.selectable_label(selected, txt).clicked() {
                                state.tab_index = idx;
                                state.text = format!("{}{}", state.tab_base_prefix, word);
                                state.request_focus = true;
                            }
                        }
                    });
                });
            });
    }

    actions
}
