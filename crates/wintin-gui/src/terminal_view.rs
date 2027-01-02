//! High-performance virtualized Terminal Viewport (`egui`).
//!
//! - Bottom-anchored output (sits flush above the command bar with zero gap).
//! - Deterministic exact-pixel tail locking (zero 1-frame `stick_to_bottom` lag,
//!   zero bounce or flicker when bursts of MUD lines arrive).
//! - O(visible_rows) rendering at 200,000+ lines with exact character-cell
//!   selection, live Ctrl+F search highlights, and clickable URLs.

use crate::fonts::MONO_BOLD_FAMILY;
use crate::theme::{button, card_frame, compact_button, text_input, ThemePalette};
use egui::{
    Align2, CornerRadius, CursorIcon, FontFamily, FontId, Id, Key, Margin, Modifiers, Pos2, Rect,
    Response, RichText, ScrollArea, Sense, Stroke, TextFormat, TextStyle, Ui, Vec2,
    text::LayoutJob,
};
use std::collections::HashMap;
use std::sync::Arc;
use wintin_core::{ScreenBuffer, ScreenLine, SearchMatch};

/// Character cell position inside a `ScreenBuffer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellPos {
    pub line: usize,
    pub col: usize,
}

/// Actions requested by the terminal viewport for the parent app to fulfill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalAction {
    CopyText(String),
    SaveSelectionToFile(String),
    ClearBuffer,
    FocusInput,
    OpenUrl(String),
    MatchMainWindowSize,
    Reconnect,
}

/// Persistent view state for a terminal viewport (scroll lock, selection, search).
#[derive(Debug, Clone)]
pub struct TerminalViewState {
    pub follow_tail: bool,
    pub unread_while_scrolled: usize,
    pub last_seen_lines: usize,
    pub last_seen_version: u64,
    pub last_seen_purged: u64,
    pub last_top_row: usize,
    pub scroll_to_line: Option<usize>,

    pub selection_anchor: Option<CellPos>,
    pub selection_head: Option<CellPos>,
    pub dragging: bool,

    // Ctrl+F search bar state
    pub search_open: bool,
    pub search_query: String,
    pub search_case_sensitive: bool,
    pub search_matches: Vec<SearchMatch>,
    pub search_current: usize,
    pub search_dirty: bool,
    pub focus_search_next: bool,

    // Per-line shaped Galley cache for O(1) steady-state frame rendering.
    galley_cache_key: (u32, bool, [u8; 3], usize),
    galley_cache: HashMap<u64, (usize, usize, Arc<egui::Galley>)>,
}

impl Default for TerminalViewState {
    fn default() -> Self {
        Self {
            follow_tail: true,
            unread_while_scrolled: 0,
            last_seen_lines: 0,
            last_seen_version: 0,
            last_seen_purged: 0,
            last_top_row: 0,
            scroll_to_line: None,
            selection_anchor: None,
            selection_head: None,
            dragging: false,
            search_open: false,
            search_query: String::new(),
            search_case_sensitive: false,
            search_matches: Vec::new(),
            search_current: 0,
            search_dirty: false,
            focus_search_next: false,
            galley_cache_key: (0, false, [0, 0, 0], 0),
            galley_cache: HashMap::new(),
        }
    }
}

impl TerminalViewState {
    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
        self.selection_head = None;
        self.dragging = false;
    }

    pub fn has_selection(&self) -> bool {
        matches!(
            (self.selection_anchor, self.selection_head),
            (Some(a), Some(b)) if a != b
        )
    }

    pub fn ordered_selection(&self) -> Option<(CellPos, CellPos)> {
        let (a, b) = (self.selection_anchor?, self.selection_head?);
        if a == b {
            None
        } else if a <= b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    pub fn select_all(&mut self, buf: &ScreenBuffer) {
        if buf.is_empty() {
            return;
        }
        let last_row = buf.len() - 1;
        let last_col = buf
            .get(last_row)
            .map(|l| l.plain.chars().count())
            .unwrap_or(0);
        self.selection_anchor = Some(CellPos { line: 0, col: 0 });
        self.selection_head = Some(CellPos {
            line: last_row,
            col: last_col,
        });
    }

    pub fn selected_text(&self, buf: &ScreenBuffer) -> Option<String> {
        let (start, end) = self.ordered_selection()?;
        Some(buf.extract_selection(start.line, start.col, end.line, end.col))
    }

    pub fn open_search(&mut self) {
        self.search_open = true;
        self.focus_search_next = true;
        self.search_dirty = true;
    }

    pub fn close_search(&mut self) {
        self.search_open = false;
        self.search_matches.clear();
        self.search_current = 0;
    }

    pub fn jump_to_bottom(&mut self) {
        self.follow_tail = true;
        self.unread_while_scrolled = 0;
        self.scroll_to_line = None;
    }

    pub fn page_scroll(&mut self, up: bool, visible_rows: usize, total_rows: usize) {
        let step = visible_rows.saturating_sub(2).max(1);
        let anchor = if self.follow_tail {
            total_rows.saturating_sub(visible_rows)
        } else {
            self.scroll_to_line.unwrap_or(self.last_top_row)
        };
        if up {
            self.follow_tail = false;
            self.scroll_to_line = Some(anchor.saturating_sub(step));
        } else {
            let max_top = total_rows.saturating_sub(visible_rows);
            let next = (anchor + step).min(max_top);
            if next >= max_top {
                self.jump_to_bottom();
            } else {
                self.scroll_to_line = Some(next);
            }
        }
    }

    fn sync_buffer_changes(&mut self, buf: &ScreenBuffer) {
        let prev_total = self.last_seen_purged + self.last_seen_lines as u64;
        if buf.purged_lines() != self.last_seen_purged {
            let delta = buf.purged_lines().saturating_sub(self.last_seen_purged) as usize;
            self.last_top_row = self.last_top_row.saturating_sub(delta);
            match (&mut self.selection_anchor, &mut self.selection_head) {
                (Some(a), Some(h)) if a.line < delta && h.line < delta => {
                    self.clear_selection();
                }
                (anchor, head) => {
                    if let Some(a) = anchor {
                        if a.line < delta {
                            a.line = 0;
                            a.col = 0;
                        } else {
                            a.line -= delta;
                        }
                    }
                    if let Some(h) = head {
                        if h.line < delta {
                            h.line = 0;
                            h.col = 0;
                        } else {
                            h.line -= delta;
                        }
                    }
                }
            }
            self.last_seen_purged = buf.purged_lines();
        }

        if buf.version() != self.last_seen_version {
            let new_len = buf.len();
            let new_total = buf.purged_lines() + new_len as u64;
            if self.last_seen_version != 0 && !self.follow_tail && new_total > prev_total {
                self.unread_while_scrolled = self
                    .unread_while_scrolled
                    .saturating_add((new_total - prev_total) as usize);
            }
            self.last_seen_lines = new_len;
            self.last_seen_version = buf.version();
            if self.search_open && !self.search_query.is_empty() {
                self.search_dirty = true;
            }
        }

        if self.search_dirty {
            self.search_matches = buf.search(&self.search_query, self.search_case_sensitive);
            if self.search_matches.is_empty() {
                self.search_current = 0;
            } else if self.search_current >= self.search_matches.len() {
                self.search_current = self.search_matches.len() - 1;
            }
            self.search_dirty = false;
        }
    }
}

/// Render the virtualized bottom-anchored terminal viewport and return emitted actions.
#[allow(clippy::too_many_arguments)]
pub fn show_terminal_viewport(
    ui: &mut Ui,
    id_salt: &str,
    buffer: &ScreenBuffer,
    state: &mut TerminalViewState,
    palette: &ThemePalette,
    font_size: f32,
    line_height_mult: f32,
    raw_ansi_mode: bool,
    is_popout: bool,
    show_reconnect: bool,
) -> (Vec<TerminalAction>, usize) {
    let mut actions = Vec::new();
    state.sync_buffer_changes(buffer);

    let mono_font = FontId::monospace(font_size);
    let bold_font = FontId::new(font_size, FontFamily::Name(MONO_BOLD_FAMILY.into()));
    let (char_width, base_height) = ui.fonts_mut(|f| {
        let cw = f.glyph_width(&mono_font, 'W').max(font_size * 0.56);
        let rh = f.row_height(&mono_font).max(font_size);
        (cw, rh)
    });
    let row_height = (base_height * line_height_mult).ceil();
    // Exclude trailing empty cursor line(s) created by `\r\n` so the last visible line
    // sits tightly above the command bar with zero wasted bottom gap.
    let mut total_rows = buffer.len();
    while total_rows > 0 && buffer.lines()[total_rows - 1].plain.is_empty() {
        total_rows -= 1;
    }
    let outer_rect = ui.available_rect_before_wrap();
    let viewport_h = outer_rect.height().max(row_height);
    let visible_rows_est = ((viewport_h / row_height).floor() as usize).max(1);
    let padding_x = 12.0f32;
    let padding_y = 8.0f32;
    let bottom_pad = 4.0f32;
    let max_cols = (((outer_rect.width() - padding_x * 2.0) / char_width).floor() as usize).max(8);

    let cache_key = (
        font_size.to_bits(),
        raw_ansi_mode,
        palette.terminal_fg,
        max_cols,
    );
    if state.galley_cache_key != cache_key {
        state.galley_cache.clear();
        state.galley_cache_key = cache_key;
    }

    // Solid terminal background across the entire viewport.
    ui.painter()
        .rect_filled(outer_rect, 0.0, palette.terminal_bg());

    // Bottom-anchor content so output always sits flush above the command bar with zero gap.
    let content_rows_h = total_rows as f32 * row_height + bottom_pad;
    let top_pad = (viewport_h - content_rows_h).max(0.0).floor();
    let total_h = (top_pad + content_rows_h).max(viewport_h);
    let exact_bottom = (total_h - viewport_h).max(0.0);

    // Binary-search only visible search matches inside `show_viewport` (O(log M + visible))
    // instead of allocating a full-buffer HashMap every frame.
    let mut visible_row_matches: Vec<(usize, usize, bool)> = Vec::new();

    let selection_range = state.ordered_selection();
    let mut clicked_without_drag = false;
    let mut hovered_url: Option<String> = None;

    // Explicitly unlock tail-follow ONLY on user upward scroll (never when new MUD lines arrive).
    let mut scrolled_up_this_frame = false;
    if let Some(hover_pos) = ui.input(|i| i.pointer.hover_pos()) {
        if outer_rect.contains(hover_pos) {
            let scroll_delta_y = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll_delta_y > 0.5 && exact_bottom > 1.0 {
                state.follow_tail = false;
                scrolled_up_this_frame = true;
            }
        }
    }

    let mut scroll = ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .stick_to_bottom(false);

    if let Some(target_row) = state.scroll_to_line.take() {
        let target_y =
            (top_pad + target_row as f32 * row_height - viewport_h * 0.35).clamp(0.0, exact_bottom);
        scroll = scroll.vertical_scroll_offset(target_y);
    } else if state.follow_tail {
        // Exact deterministic bottom offset on the same frame new lines arrive: zero bounce/flicker!
        scroll = scroll.vertical_scroll_offset(exact_bottom);
    }

    let scroll_output = scroll.show_viewport(ui, |ui, viewport| {
        let avail_w = ui.available_width().max(200.0);
        let (canvas_rect, _) =
            ui.allocate_exact_size(Vec2::new(avail_w, total_h), Sense::hover());

        if total_rows == 0 {
            return;
        }

        let first_row =
            (((viewport.min.y - top_pad).max(0.0) / row_height).floor() as usize).min(total_rows);
        state.last_top_row = first_row;
        let last_row =
            (((viewport.max.y - top_pad).max(0.0) / row_height).ceil() as usize).min(total_rows);

        // Sliding-window prune for galley cache: keep visible + nearby rows warm so
        // scrolling never hits a full-cache-clear frame spike.
        if state.galley_cache.len() > 768 {
            let min_keep = buffer
                .purged_lines()
                .saturating_add(first_row as u64)
                .saturating_sub(128);
            let max_keep = buffer
                .purged_lines()
                .saturating_add(last_row as u64)
                .saturating_add(128);
            state
                .galley_cache
                .retain(|&abs_id, _| abs_id >= min_keep && abs_id <= max_keep);
        }

        let mut match_cursor = if state.search_open && !state.search_matches.is_empty() {
            state
                .search_matches
                .partition_point(|m| m.line < first_row)
        } else {
            state.search_matches.len()
        };

        for row_idx in first_row..last_row {
            let row_y = (canvas_rect.min.y + top_pad + row_idx as f32 * row_height).round();
            let rect = Rect::from_min_size(
                Pos2::new(canvas_rect.min.x, row_y),
                Vec2::new(avail_w, row_height),
            );
            let response = ui
                .interact(
                    rect,
                    ui.scope_id().with((id_salt, "row", row_idx)),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::Text);

            let line = &buffer.lines()[row_idx];
            let text_origin = Pos2::new((rect.min.x + padding_x).round(), rect.min.y);

            handle_row_pointer(
                ui,
                &response,
                row_idx,
                line,
                text_origin.x,
                char_width,
                state,
                &mut clicked_without_drag,
                &mut hovered_url,
                &mut actions,
            );

            let abs_line_id = buffer.purged_lines() + row_idx as u64;
            let cacheable = row_idx + 1 < total_rows;

            visible_row_matches.clear();
            if state.search_open {
                while match_cursor < state.search_matches.len()
                    && state.search_matches[match_cursor].line < row_idx
                {
                    match_cursor += 1;
                }
                while match_cursor < state.search_matches.len()
                    && state.search_matches[match_cursor].line == row_idx
                {
                    let m = &state.search_matches[match_cursor];
                    visible_row_matches.push((
                        m.col_start,
                        m.col_end,
                        match_cursor == state.search_current,
                    ));
                    match_cursor += 1;
                }
            }
            let row_matches = if visible_row_matches.is_empty() {
                None
            } else {
                Some(&visible_row_matches)
            };

            let overflowed = paint_terminal_line(
                ui,
                rect,
                text_origin,
                row_idx,
                abs_line_id,
                cacheable,
                line,
                palette,
                &mono_font,
                &bold_font,
                char_width,
                row_height,
                max_cols,
                raw_ansi_mode,
                selection_range,
                row_matches,
                &mut state.galley_cache,
            );

            let response = if overflowed && !state.dragging {
                let tooltip_w = (outer_rect.width() * 0.72).clamp(320.0, 620.0);
                response.on_hover_ui(|ui| {
                    ui.set_max_width(tooltip_w);
                    let job = build_line_layout_job(
                        line,
                        palette,
                        &mono_font,
                        &bold_font,
                        raw_ansi_mode,
                        None,
                        tooltip_w,
                    );
                    ui.label(job);
                })
            } else {
                response
            };

            response.context_menu(|ui| {
                let has_sel = state.has_selection();
                if ui.add_enabled(has_sel, button("Copy   Ctrl+C")).clicked() {
                    if let Some(txt) = state.selected_text(buffer) {
                        actions.push(TerminalAction::CopyText(txt));
                    }
                    ui.close();
                }
                if ui
                    .add_enabled(has_sel, button("Save Selection..."))
                    .clicked()
                {
                    if let Some(txt) = state.selected_text(buffer) {
                        actions.push(TerminalAction::SaveSelectionToFile(txt));
                    }
                    ui.close();
                }
                if ui.button("Select All   Ctrl+A").clicked() {
                    state.select_all(buffer);
                    ui.close();
                }
                ui.separator();
                if ui.button("Find   Ctrl+F").clicked() {
                    state.open_search();
                    ui.close();
                }
                if ui.button("Clear Output").clicked() {
                    state.clear_selection();
                    actions.push(TerminalAction::ClearBuffer);
                    ui.close();
                }
                if is_popout {
                    ui.separator();
                    if show_reconnect && ui.button("Reconnect").clicked() {
                        actions.push(TerminalAction::Reconnect);
                        ui.close();
                    }
                    if ui.button("Make same size as main window").clicked() {
                        actions.push(TerminalAction::MatchMainWindowSize);
                        ui.close();
                    }
                }
            });
        }

        // Smooth, continuous drag-selection tracking across rows and viewport edges
        // (never stalls when dragging fast or past the top/bottom/left/right edges).
        if state.dragging {
            if ui.input(|i| i.pointer.primary_down()) {
                if let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) {
                    if total_rows > 0 {
                        let rel_y = pointer.y - (canvas_rect.min.y + top_pad);
                        let raw_row = (rel_y / row_height).floor() as isize;
                        let clamped_row = raw_row
                            .clamp(first_row as isize, (last_row.saturating_sub(1)) as isize)
                            as usize;
                        let text_x = (canvas_rect.min.x + padding_x).round();
                        let line_len = buffer.lines()[clamped_row].plain.chars().count();
                        let col = if pointer.x <= text_x {
                            0
                        } else {
                            (((pointer.x - text_x) / char_width).round() as usize).min(line_len)
                        };
                        state.selection_head = Some(CellPos {
                            line: clamped_row,
                            col,
                        });
                    }
                }
            } else {
                state.dragging = false;
            }
        }
    });

    // Update follow_tail only from explicit user scroll gestures.
    let cur_offset = scroll_output.state.clamped_offset().y;
    let at_bottom = exact_bottom <= 1.0 || cur_offset >= exact_bottom - row_height * 0.5;
    if at_bottom && !state.follow_tail && !scrolled_up_this_frame && !state.dragging {
        state.follow_tail = true;
        state.unread_while_scrolled = 0;
    } else if !at_bottom
        && state.follow_tail
        && ui.input(|i| i.pointer.primary_down())
        && cur_offset < exact_bottom - row_height * 1.5
    {
        // User actively dragged the scrollbar thumb upward.
        state.follow_tail = false;
    }

    // Copy active terminal selection on Ctrl+C / Event::Copy in both main tabs
    // and detached OS windows, without stealing Ctrl+C from a focused TextEdit
    // in THIS viewport (ignoring global focus owned by a different OS window).
    let focus_in_this_vp = ui
        .ctx()
        .data(|d| d.get_temp::<egui::ViewportId>(Id::unique("wintin_focused_vp")))
        == Some(ui.ctx().viewport_id());
    let local_text_focused = ui.ctx().egui_wants_keyboard_input() && focus_in_this_vp;
    if state.has_selection() && !state.search_open && !local_text_focused {
        let copy_pressed = ui.input_mut(|i| {
            let mut had_copy = false;
            i.events.retain(|ev| {
                if matches!(ev, egui::Event::Copy) {
                    had_copy = true;
                    false
                } else {
                    true
                }
            });
            had_copy || i.consume_key(Modifiers::COMMAND, Key::C)
        });
        if copy_pressed {
            if let Some(txt) = state.selected_text(buffer) {
                actions.push(TerminalAction::CopyText(txt));
            }
        }
    }

    if hovered_url.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    if clicked_without_drag && !state.search_open {
        actions.push(TerminalAction::FocusInput);
    }

    if state.search_open {
        show_search_overlay(ui, id_salt, outer_rect, state, palette, padding_x, padding_y);
    }

    if !state.follow_tail && exact_bottom > 1.0 {
        show_scroll_lock_pill(ui, id_salt, outer_rect, state, palette);
    }

    (actions, visible_rows_est)
}

#[allow(clippy::too_many_arguments)]
fn handle_row_pointer(
    ui: &Ui,
    response: &Response,
    row_idx: usize,
    line: &ScreenLine,
    text_x: f32,
    char_width: f32,
    state: &mut TerminalViewState,
    clicked_without_drag: &mut bool,
    hovered_url: &mut Option<String>,
    actions: &mut Vec<TerminalAction>,
) {
    let line_len = line.plain.chars().count();
    let col_from_x = |x: f32| -> usize {
        if x <= text_x {
            0
        } else {
            (((x - text_x) / char_width).round() as usize).min(line_len)
        }
    };

    if let Some(hover) = response.hover_pos() {
        let col = col_from_x(hover.x);
        if let Some(url) = find_url_at_col(&line.plain, col) {
            *hovered_url = Some(url.to_string());
        }
    }

    if response.triple_clicked() {
        if let Some(fid) = ui.memory(|m| m.focused()) {
            ui.memory_mut(|m| m.surrender_focus(fid));
        }
        state.selection_anchor = Some(CellPos {
            line: row_idx,
            col: 0,
        });
        state.selection_head = Some(CellPos {
            line: row_idx,
            col: line_len,
        });
        state.dragging = false;
        return;
    }

    if response.double_clicked() {
        if let Some(fid) = ui.memory(|m| m.focused()) {
            ui.memory_mut(|m| m.surrender_focus(fid));
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let col = col_from_x(pos.x);
            let (ws, we) = word_bounds_at(&line.plain, col);
            state.selection_anchor = Some(CellPos {
                line: row_idx,
                col: ws,
            });
            state.selection_head = Some(CellPos {
                line: row_idx,
                col: we,
            });
            state.dragging = false;
        }
        return;
    }

    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let col = col_from_x(pos.x);
            let ctrl_or_cmd = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            if ctrl_or_cmd {
                if let Some(url) = find_url_at_col(&line.plain, col) {
                    actions.push(TerminalAction::OpenUrl(url.to_string()));
                    return;
                }
            }
            if ui.input(|i| i.modifiers.shift) && state.selection_anchor.is_some() {
                state.selection_head = Some(CellPos { line: row_idx, col });
            } else {
                state.clear_selection();
                *clicked_without_drag = true;
            }
        }
    }

    if response.drag_started() {
        if let Some(fid) = ui.memory(|m| m.focused()) {
            ui.memory_mut(|m| m.surrender_focus(fid));
        }
        // Anchor at the exact mouse-down origin (`press_origin`) rather than the
        // post-threshold drag position so the first character is never skipped.
        let anchor_pos = ui
            .input(|i| i.pointer.press_origin())
            .or_else(|| response.interact_pointer_pos());
        if let Some(pos) = anchor_pos {
            let anchor_col = col_from_x(pos.x);
            let head_col = response
                .interact_pointer_pos()
                .map(|p| col_from_x(p.x))
                .unwrap_or(anchor_col);
            state.selection_anchor = Some(CellPos {
                line: row_idx,
                col: anchor_col,
            });
            state.selection_head = Some(CellPos {
                line: row_idx,
                col: head_col,
            });
            state.dragging = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_terminal_line(
    ui: &Ui,
    row_rect: Rect,
    text_origin: Pos2,
    row_idx: usize,
    abs_line_id: u64,
    cacheable: bool,
    line: &ScreenLine,
    palette: &ThemePalette,
    mono_font: &FontId,
    bold_font: &FontId,
    char_width: f32,
    row_height: f32,
    max_cols: usize,
    raw_ansi_mode: bool,
    selection_range: Option<(CellPos, CellPos)>,
    search_hits: Option<&Vec<(usize, usize, bool)>>,
    galley_cache: &mut HashMap<u64, (usize, usize, Arc<egui::Galley>)>,
) -> bool {
    let painter = ui.painter();
    let line_text = if raw_ansi_mode {
        line.raw.as_str()
    } else {
        line.plain.as_str()
    };
    let overflowed = line_text.len() > max_cols && line_text.chars().count() > max_cols;
    let trunc_cols = if overflowed {
        Some(max_cols.saturating_sub(3))
    } else {
        None
    };
    let max_text_x = trunc_cols
        .map(|c| text_origin.x + c as f32 * char_width)
        .unwrap_or(row_rect.max.x);

    // 1. ANSI span background fills (clamped before the inline `...` overflow marker).
    if !raw_ansi_mode {
        let mut col_offset = 0usize;
        for span in &line.spans {
            let span_cols = span.text.chars().count();
            let (_, bg_opt) = palette.resolve_style(span.style);
            if let Some(bg_col) = bg_opt {
                let x0 = text_origin.x + col_offset as f32 * char_width;
                let x1 = (x0 + span_cols as f32 * char_width).min(max_text_x);
                if x1 > x0 {
                    let bg_rect = Rect::from_min_max(
                        Pos2::new(x0, row_rect.min.y),
                        Pos2::new(x1, row_rect.max.y),
                    );
                    painter.rect_filled(bg_rect, 0.0, bg_col);
                }
            }
            col_offset += span_cols;
        }
    }

    // 2. Search match highlights (clamped before the `...` overflow pill).
    if let Some(hits) = search_hits {
        for &(c0, c1, is_active) in hits {
            let x0 = text_origin.x + c0 as f32 * char_width;
            let x1 = (text_origin.x + c1 as f32 * char_width).min(max_text_x);
            if x1 <= x0 {
                continue;
            }
            let fill = if is_active {
                ThemePalette::rgba(palette.search_active_bg)
            } else {
                ThemePalette::rgba(palette.search_match_bg)
            };
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x0, row_rect.min.y + 1.0),
                    Pos2::new(x1, row_rect.max.y - 1.0),
                ),
                CornerRadius::same(2),
                fill,
            );
        }
    }

    // 3. Selection highlight (clamped before the `...` overflow pill).
    if let Some((start, end)) = selection_range {
        if row_idx >= start.line && row_idx <= end.line {
            let line_cols = line.plain.chars().count();
            let sel_c0 = if row_idx == start.line { start.col } else { 0 };
            let sel_c1 = if row_idx == end.line {
                end.col
            } else {
                line_cols.max(1)
            };
            if sel_c1 > sel_c0 {
                let x0 = text_origin.x + sel_c0 as f32 * char_width;
                let x1 = (text_origin.x + sel_c1 as f32 * char_width).min(max_text_x);
                if x1 > x0 {
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(x0, row_rect.min.y),
                            Pos2::new(x1, row_rect.max.y),
                        ),
                        0.0,
                        ThemePalette::rgba(palette.selection_bg),
                    );
                }
            }
        }
    }

    // 4. Layout (or reuse cached Galley) and paint text snapped to integer pixels.
    if !raw_ansi_mode && line.spans.is_empty() {
        return false;
    }

    let sig = (line.plain.len(), line.spans.len());
    let galley = if cacheable
        && galley_cache
            .get(&abs_line_id)
            .is_some_and(|(plen, slen, _)| (*plen, *slen) == sig)
    {
        Arc::clone(&galley_cache[&abs_line_id].2)
    } else {
        let g = build_line_galley(
            ui,
            line,
            palette,
            mono_font,
            bold_font,
            raw_ansi_mode,
            trunc_cols,
        );
        if cacheable {
            galley_cache.insert(abs_line_id, (sig.0, sig.1, Arc::clone(&g)));
        }
        g
    };
    let y_offset = ((row_height - galley.size().y) * 0.5).max(0.0).round();
    painter.galley(
        Pos2::new(text_origin.x, row_rect.min.y + y_offset),
        galley,
        palette.terminal_fg(),
    );
    overflowed
}

fn build_line_layout_job(
    line: &ScreenLine,
    palette: &ThemePalette,
    mono_font: &FontId,
    bold_font: &FontId,
    raw_ansi_mode: bool,
    trunc_cols: Option<usize>,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;

    if raw_ansi_mode {
        let escaped = line.raw.replace('\x1b', "ESC");
        let text: String = match trunc_cols {
            Some(max_c) => escaped.chars().take(max_c).collect(),
            None => escaped,
        };
        job.append(
            &text,
            0.0,
            TextFormat {
                font_id: mono_font.clone(),
                color: palette.terminal_fg(),
                ..Default::default()
            },
        );
    } else {
        let mut remaining = trunc_cols.unwrap_or(usize::MAX);
        for span in &line.spans {
            if remaining == 0 {
                break;
            }
            let (fg, _) = palette.resolve_style(span.style);
            let font_id = if span.style.bold {
                bold_font.clone()
            } else {
                mono_font.clone()
            };
            let underline = if span.style.underline {
                Stroke::new(1.0, fg)
            } else {
                Stroke::NONE
            };
            let fmt = TextFormat {
                font_id,
                color: fg,
                italics: span.style.italic,
                underline,
                ..Default::default()
            };
            let span_chars = if span.text.is_ascii() {
                span.text.len()
            } else {
                span.text.chars().count()
            };
            if span_chars <= remaining {
                job.append(&span.text, 0.0, fmt);
                remaining -= span_chars;
            } else {
                let cut_end = if span.text.is_ascii() {
                    remaining
                } else {
                    span.text
                        .char_indices()
                        .nth(remaining)
                        .map(|(idx, _)| idx)
                        .unwrap_or(span.text.len())
                };
                job.append(&span.text[..cut_end], 0.0, fmt);
                remaining = 0;
            }
        }
    }

    if trunc_cols.is_some() {
        job.append(
            "...",
            3.0,
            TextFormat {
                font_id: FontId::proportional(mono_font.size),
                color: palette.overflow_ellipsis_fg(),
                ..Default::default()
            },
        );
    }

    job
}

fn build_line_galley(
    ui: &Ui,
    line: &ScreenLine,
    palette: &ThemePalette,
    mono_font: &FontId,
    bold_font: &FontId,
    raw_ansi_mode: bool,
    trunc_cols: Option<usize>,
) -> Arc<egui::Galley> {
    let job = build_line_layout_job(
        line,
        palette,
        mono_font,
        bold_font,
        raw_ansi_mode,
        trunc_cols,
        f32::INFINITY,
    );
    ui.fonts_mut(|f| f.layout_job(job))
}

fn show_search_overlay(
    ui: &mut Ui,
    id_salt: &str,
    outer_rect: Rect,
    state: &mut TerminalViewState,
    palette: &ThemePalette,
    pad_x: f32,
    pad_y: f32,
) {
    let overlay_w = 350.0f32.min(outer_rect.width() - pad_x * 2.0).max(220.0);
    let pos = Pos2::new(outer_rect.max.x - overlay_w - pad_x, outer_rect.min.y + pad_y);

    egui::Area::new(Id::unique((id_salt, "search_overlay")))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            card_frame(palette)
                .fill(palette.surface_bg())
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(overlay_w - 16.0);
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            text_input(&mut state.search_query)
                                .id(Id::unique((id_salt, "search_input")))
                                .desired_width(155.0)
                                .hint_text("Find...")
                                .font(TextStyle::Body),
                        );
                        if state.focus_search_next {
                            resp.request_focus();
                            state.focus_search_next = false;
                        }
                        if resp.changed() {
                            state.search_dirty = true;
                        }
                        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                            state.close_search();
                            return;
                        }
                        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            let back = ui.input(|i| i.modifiers.matches_exact(Modifiers::SHIFT));
                            step_search(state, back);
                        }

                        if ui
                            .selectable_label(
                                state.search_case_sensitive,
                                RichText::new("Aa").color(palette.terminal_fg()),
                            )
                            .on_hover_text("Match case")
                            .clicked()
                        {
                            state.search_case_sensitive = !state.search_case_sensitive;
                            state.search_dirty = true;
                        }

                        let label = if state.search_query.is_empty() || state.search_matches.is_empty() {
                            "0/0".to_string()
                        } else {
                            format!("{}/{}", state.search_current + 1, state.search_matches.len())
                        };
                        ui.label(RichText::new(label).small().color(palette.muted_fg()));

                        if ui.add(compact_button("<")).clicked() {
                            step_search(state, true);
                        }
                        if ui.add(compact_button(">")).clicked() {
                            step_search(state, false);
                        }
                        if ui.add(compact_button("×")).clicked() {
                            state.close_search();
                        }
                    });
                });
        });
}

fn step_search(state: &mut TerminalViewState, backwards: bool) {
    if state.search_matches.is_empty() {
        return;
    }
    if backwards {
        state.search_current = if state.search_current == 0 {
            state.search_matches.len() - 1
        } else {
            state.search_current - 1
        };
    } else {
        state.search_current = (state.search_current + 1) % state.search_matches.len();
    }
    state.follow_tail = false;
    state.scroll_to_line = Some(state.search_matches[state.search_current].line);
}

fn show_scroll_lock_pill(
    ui: &mut Ui,
    id_salt: &str,
    outer_rect: Rect,
    state: &mut TerminalViewState,
    _palette: &ThemePalette,
) {
    let label = if state.unread_while_scrolled > 0 {
        format!("Bottom ({} new)", state.unread_while_scrolled)
    } else {
        "Bottom".to_string()
    };

    egui::Area::new(Id::unique((id_salt, "scroll_lock_pill")))
        .fixed_pos(Pos2::new(outer_rect.max.x - 16.0, outer_rect.max.y - 10.0))
        .pivot(Align2::RIGHT_BOTTOM)
        .constrain_to(outer_rect)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if ui.add(compact_button(&label)).clicked() {
                state.jump_to_bottom();
            }
        });
}

fn word_bounds_at(line: &str, col: usize) -> (usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let idx = col.min(chars.len() - 1);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    if !is_word(chars[idx]) {
        return (idx, (idx + 1).min(chars.len()));
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    (start, end)
}

fn find_url_at_col(line: &str, col: usize) -> Option<&str> {
    if !line.contains("http://") && !line.contains("https://") && !line.contains("www.") {
        return None;
    }
    let mut char_idx = 0usize;
    for token in line.split_inclusive(' ') {
        let trimmed = token
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | ',' | '.'));
        let len = trimmed.chars().count();
        if col >= char_idx
            && col < char_idx + len
            && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        {
            return Some(trimmed);
        }
        char_idx += token.chars().count();
    }
    None
}
