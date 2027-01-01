//! Recursive split-pane dock tree with draggable, stackable tabs, draggable
//! splitters, and a 5-way drop compass (Center / Left / Right / Top / Bottom).

use crate::theme::ThemePalette;
use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};

/// Any tab that can live inside a dock pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabId {
    Session(u64),
    ChildWindow(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    Horizontal, // Left | Right
    Vertical,   // Top / Bottom
}

/// 5-way drag-and-drop compass zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// Recursive binary split tree of tab panes.
#[derive(Debug, Clone)]
pub enum DockNode {
    Leaf {
        id: u64,
        tabs: Vec<TabId>,
        active: usize,
    },
    Split {
        id: u64,
        dir: SplitDir,
        ratio: f32,
        first: Box<DockNode>,
        second: Box<DockNode>,
    },
}

/// Top-level dock workspace state.
#[derive(Debug, Clone)]
pub struct DockState {
    pub root: DockNode,
    pub focused_leaf: u64,
    pub dragging_tab: Option<(u64, TabId)>,
    next_id: u64,
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            root: DockNode::Leaf {
                id: 1,
                tabs: Vec::new(),
                active: 0,
            },
            focused_leaf: 1,
            dragging_tab: None,
            next_id: 2,
        }
    }
}

impl DockState {
    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn is_empty(&self) -> bool {
        self.all_tabs().is_empty()
    }

    pub fn all_tabs(&self) -> Vec<TabId> {
        let mut out = Vec::new();
        collect_tabs(&self.root, &mut out);
        out
    }

    pub fn contains(&self, tab: &TabId) -> bool {
        self.all_tabs().contains(tab)
    }

    /// Return the currently active tab in the focused leaf pane (if any).
    pub fn focused_tab(&self) -> Option<TabId> {
        find_leaf(&self.root, self.focused_leaf)
            .and_then(|(tabs, active)| tabs.get(active).cloned())
            .or_else(|| first_active_tab(&self.root))
    }

    /// Open a tab (activating it if already present, otherwise appending to the focused leaf).
    pub fn open_or_focus(&mut self, tab: TabId) {
        if let Some(leaf_id) = activate_existing(&mut self.root, &tab) {
            self.focused_leaf = leaf_id;
            return;
        }
        if !insert_into_leaf(&mut self.root, self.focused_leaf, tab.clone(), true) {
            let first = first_leaf_id(&self.root);
            self.focused_leaf = first;
            insert_into_leaf(&mut self.root, first, tab, true);
        }
    }

    /// Add a tab in the background without stealing focus from the current tab.
    pub fn add_background_tab(&mut self, tab: TabId) {
        if self.contains(&tab) {
            return;
        }
        if !insert_into_leaf(&mut self.root, self.focused_leaf, tab.clone(), false) {
            let first = first_leaf_id(&self.root);
            insert_into_leaf(&mut self.root, first, tab, false);
        }
    }

    /// Remove a tab from whichever pane owns it and collapse empty split branches.
    pub fn remove_tab(&mut self, tab: &TabId) {
        remove_tab_rec(&mut self.root, tab);
        collapse_empty(&mut self.root);
        if find_leaf(&self.root, self.focused_leaf).is_none() {
            self.focused_leaf = first_leaf_id(&self.root);
        }
    }

    /// Move `tab` from `src_leaf` into `target_leaf` at `zone` (stacking or 4-way splitting).
    pub fn drop_tab(&mut self, src_leaf: u64, tab: TabId, target_leaf: u64, zone: DropZone) {
        if src_leaf == target_leaf && zone == DropZone::Center {
            // Already stacked in this leaf; just ensure it is active.
            if let Some(leaf_id) = activate_existing(&mut self.root, &tab) {
                self.focused_leaf = leaf_id;
            }
            return;
        }

        // Prevent splitting a single-tab leaf against itself (no-op).
        if src_leaf == target_leaf {
            if let Some((tabs, _)) = find_leaf(&self.root, src_leaf) {
                if tabs.len() <= 1 {
                    return;
                }
            }
        }

        remove_tab_rec(&mut self.root, &tab);
        let new_leaf_id = self.alloc_id();
        let new_split_id = self.alloc_id();

        let landed_leaf = apply_drop(
            &mut self.root,
            target_leaf,
            tab.clone(),
            zone,
            new_leaf_id,
            new_split_id,
        );
        collapse_empty(&mut self.root);

        if let Some(lid) = landed_leaf {
            self.focused_leaf = lid;
        } else {
            self.open_or_focus(tab);
        }
    }

    /// Drop an external tab (for example, dragged back from a detached OS window)
    /// into `target_leaf` at `zone`.
    pub fn drop_external_tab(&mut self, tab: TabId, target_leaf: u64, zone: DropZone) {
        if self.is_empty() {
            self.open_or_focus(tab);
            return;
        }
        remove_tab_rec(&mut self.root, &tab);
        let new_leaf_id = self.alloc_id();
        let new_split_id = self.alloc_id();
        let landed_leaf = apply_drop(
            &mut self.root,
            target_leaf,
            tab.clone(),
            zone,
            new_leaf_id,
            new_split_id,
        );
        collapse_empty(&mut self.root);
        if let Some(lid) = landed_leaf {
            self.focused_leaf = lid;
        } else {
            self.open_or_focus(tab);
        }
    }

    /// Reorder a tab within its current tab strip or insert it at an exact slot
    /// in another pane's tab strip.
    pub fn move_tab_to_index(
        &mut self,
        src_leaf: u64,
        tab: TabId,
        dst_leaf: u64,
        insert_idx: usize,
    ) {
        if src_leaf == dst_leaf {
            reorder_tab_in_leaf(&mut self.root, dst_leaf, &tab, insert_idx);
            self.focused_leaf = dst_leaf;
            return;
        }
        remove_tab_rec(&mut self.root, &tab);
        if insert_tab_in_leaf(&mut self.root, dst_leaf, tab.clone(), insert_idx) {
            collapse_empty(&mut self.root);
            self.focused_leaf = dst_leaf;
        } else {
            collapse_empty(&mut self.root);
            self.open_or_focus(tab);
        }
    }
}

fn reorder_tab_in_leaf(
    node: &mut DockNode,
    target_leaf: u64,
    tab: &TabId,
    insert_idx: usize,
) -> bool {
    match node {
        DockNode::Leaf { id, tabs, active } if *id == target_leaf => {
            if let Some(old_idx) = tabs.iter().position(|t| t == tab) {
                let item = tabs.remove(old_idx);
                let mut target = if old_idx < insert_idx {
                    insert_idx.saturating_sub(1)
                } else {
                    insert_idx
                };
                if target > tabs.len() {
                    target = tabs.len();
                }
                tabs.insert(target, item);
                *active = target;
                return true;
            }
            false
        }
        DockNode::Leaf { .. } => false,
        DockNode::Split { first, second, .. } => {
            reorder_tab_in_leaf(first, target_leaf, tab, insert_idx)
                || reorder_tab_in_leaf(second, target_leaf, tab, insert_idx)
        }
    }
}

fn insert_tab_in_leaf(
    node: &mut DockNode,
    target_leaf: u64,
    tab: TabId,
    insert_idx: usize,
) -> bool {
    match node {
        DockNode::Leaf { id, tabs, active } if *id == target_leaf => {
            let idx = insert_idx.min(tabs.len());
            tabs.insert(idx, tab);
            *active = idx;
            true
        }
        DockNode::Leaf { .. } => false,
        DockNode::Split { first, second, .. } => {
            insert_tab_in_leaf(first, target_leaf, tab.clone(), insert_idx)
                || insert_tab_in_leaf(second, target_leaf, tab, insert_idx)
        }
    }
}

fn collect_tabs(node: &DockNode, out: &mut Vec<TabId>) {
    match node {
        DockNode::Leaf { tabs, .. } => out.extend(tabs.iter().cloned()),
        DockNode::Split { first, second, .. } => {
            collect_tabs(first, out);
            collect_tabs(second, out);
        }
    }
}

fn first_leaf_id(node: &DockNode) -> u64 {
    match node {
        DockNode::Leaf { id, .. } => *id,
        DockNode::Split { first, .. } => first_leaf_id(first),
    }
}

fn first_active_tab(node: &DockNode) -> Option<TabId> {
    match node {
        DockNode::Leaf { tabs, active, .. } => tabs.get(*active).cloned(),
        DockNode::Split { first, second, .. } => {
            first_active_tab(first).or_else(|| first_active_tab(second))
        }
    }
}

fn find_leaf(node: &DockNode, target: u64) -> Option<(&[TabId], usize)> {
    match node {
        DockNode::Leaf { id, tabs, active } if *id == target => Some((tabs.as_slice(), *active)),
        DockNode::Leaf { .. } => None,
        DockNode::Split { first, second, .. } => {
            find_leaf(first, target).or_else(|| find_leaf(second, target))
        }
    }
}

fn activate_existing(node: &mut DockNode, tab: &TabId) -> Option<u64> {
    match node {
        DockNode::Leaf { id, tabs, active } => {
            if let Some(pos) = tabs.iter().position(|t| t == tab) {
                *active = pos;
                return Some(*id);
            }
            None
        }
        DockNode::Split { first, second, .. } => {
            activate_existing(first, tab).or_else(|| activate_existing(second, tab))
        }
    }
}

fn insert_into_leaf(node: &mut DockNode, target: u64, tab: TabId, focus: bool) -> bool {
    match node {
        DockNode::Leaf { id, tabs, active } if *id == target => {
            tabs.push(tab);
            if focus || tabs.len() == 1 {
                *active = tabs.len() - 1;
            }
            true
        }
        DockNode::Leaf { .. } => false,
        DockNode::Split { first, second, .. } => {
            insert_into_leaf(first, target, tab.clone(), focus)
                || insert_into_leaf(second, target, tab, focus)
        }
    }
}

fn remove_tab_rec(node: &mut DockNode, tab: &TabId) {
    match node {
        DockNode::Leaf { tabs, active, .. } => {
            if let Some(pos) = tabs.iter().position(|t| t == tab) {
                tabs.remove(pos);
                if tabs.is_empty() {
                    *active = 0;
                } else if *active >= tabs.len() {
                    *active = tabs.len() - 1;
                }
            }
        }
        DockNode::Split { first, second, .. } => {
            remove_tab_rec(first, tab);
            remove_tab_rec(second, tab);
        }
    }
}

fn is_empty_leaf(node: &DockNode) -> bool {
    matches!(node, DockNode::Leaf { tabs, .. } if tabs.is_empty())
}

fn collapse_empty(node: &mut DockNode) {
    if let DockNode::Split { first, second, .. } = node {
        collapse_empty(first);
        collapse_empty(second);
        if is_empty_leaf(first) {
            let keep = std::mem::replace(
                second.as_mut(),
                DockNode::Leaf {
                    id: 0,
                    tabs: Vec::new(),
                    active: 0,
                },
            );
            *node = keep;
        } else if is_empty_leaf(second) {
            let keep = std::mem::replace(
                first.as_mut(),
                DockNode::Leaf {
                    id: 0,
                    tabs: Vec::new(),
                    active: 0,
                },
            );
            *node = keep;
        }
    }
}

fn apply_drop(
    node: &mut DockNode,
    target_leaf: u64,
    tab: TabId,
    zone: DropZone,
    new_leaf_id: u64,
    new_split_id: u64,
) -> Option<u64> {
    match node {
        DockNode::Leaf { id, tabs, active } if *id == target_leaf => {
            if zone == DropZone::Center || tabs.is_empty() {
                tabs.push(tab);
                *active = tabs.len() - 1;
                return Some(*id);
            }
            let existing = std::mem::replace(
                node,
                DockNode::Leaf {
                    id: 0,
                    tabs: Vec::new(),
                    active: 0,
                },
            );
            let created = DockNode::Leaf {
                id: new_leaf_id,
                tabs: vec![tab],
                active: 0,
            };
            let (dir, first, second) = match zone {
                DropZone::Left => (SplitDir::Horizontal, created, existing),
                DropZone::Right => (SplitDir::Horizontal, existing, created),
                DropZone::Top => (SplitDir::Vertical, created, existing),
                DropZone::Bottom => (SplitDir::Vertical, existing, created),
                DropZone::Center => unreachable!(),
            };
            *node = DockNode::Split {
                id: new_split_id,
                dir,
                ratio: 0.5,
                first: Box::new(first),
                second: Box::new(second),
            };
            Some(new_leaf_id)
        }
        DockNode::Leaf { .. } => None,
        DockNode::Split { first, second, .. } => {
            apply_drop(first, target_leaf, tab.clone(), zone, new_leaf_id, new_split_id)
                .or_else(|| apply_drop(second, target_leaf, tab, zone, new_leaf_id, new_split_id))
        }
    }
}

/// Paint drop-zone preview (and optional 5-way drag compass) over `pane_rect` and
/// return the active `DropZone` under `pointer`.
pub fn paint_five_way_compass(
    ui: &Ui,
    pane_rect: Rect,
    pointer: Pos2,
    palette: &ThemePalette,
    show_compass: bool,
) -> Option<DropZone> {
    let painter = ui.painter();
    let center = pane_rect.center();
    let btn = 28.0f32;
    let gap = 6.0f32;

    let zones = [
        (
            DropZone::Center,
            Rect::from_center_size(center, Vec2::splat(btn)),
        ),
        (
            DropZone::Left,
            Rect::from_center_size(Pos2::new(center.x - btn - gap, center.y), Vec2::splat(btn)),
        ),
        (
            DropZone::Right,
            Rect::from_center_size(Pos2::new(center.x + btn + gap, center.y), Vec2::splat(btn)),
        ),
        (
            DropZone::Top,
            Rect::from_center_size(Pos2::new(center.x, center.y - btn - gap), Vec2::splat(btn)),
        ),
        (
            DropZone::Bottom,
            Rect::from_center_size(Pos2::new(center.x, center.y + btn + gap), Vec2::splat(btn)),
        ),
    ];

    let compass_hit = if show_compass {
        zones
            .iter()
            .find(|(_, r)| r.contains(pointer))
            .map(|(z, _)| *z)
    } else {
        None
    };

    // Fallback to intuitive pane-edge zones (Left/Right/Top/Bottom 25%, Center 50%)
    // so dragging either a tab or a floating OS window snaps effortlessly without
    // having to aim at a small button hidden behind the dragged window.
    let hovered = compass_hit.or_else(|| {
        if !pane_rect.contains(pointer) {
            return None;
        }
        let rel_x = (pointer.x - pane_rect.min.x) / pane_rect.width().max(1.0);
        let rel_y = (pointer.y - pane_rect.min.y) / pane_rect.height().max(1.0);
        if rel_x < 0.25 {
            Some(DropZone::Left)
        } else if rel_x > 0.75 {
            Some(DropZone::Right)
        } else if rel_y < 0.25 {
            Some(DropZone::Top)
        } else if rel_y > 0.75 {
            Some(DropZone::Bottom)
        } else {
            Some(DropZone::Center)
        }
    });

    // Draw subtle translucent preview rectangle for the active drop target.
    if let Some(zone) = hovered {
        let preview = match zone {
            DropZone::Center => pane_rect.shrink(4.0),
            DropZone::Left => Rect::from_min_max(
                pane_rect.min,
                Pos2::new(pane_rect.center().x, pane_rect.max.y),
            )
            .shrink(4.0),
            DropZone::Right => Rect::from_min_max(
                Pos2::new(pane_rect.center().x, pane_rect.min.y),
                pane_rect.max,
            )
            .shrink(4.0),
            DropZone::Top => Rect::from_min_max(
                pane_rect.min,
                Pos2::new(pane_rect.max.x, pane_rect.center().y),
            )
            .shrink(4.0),
            DropZone::Bottom => Rect::from_min_max(
                Pos2::new(pane_rect.min.x, pane_rect.center().y),
                pane_rect.max,
            )
            .shrink(4.0),
        };
        painter.rect_filled(preview, CornerRadius::same(6), palette.drop_preview_fill());
        painter.rect_stroke(
            preview,
            CornerRadius::same(6),
            Stroke::new(1.5, palette.highlight_border()),
            egui::StrokeKind::Inside,
        );
    }

    if !show_compass {
        return hovered;
    }

    // Draw the 5-way compass buttons.
    let bg_plate = Rect::from_center_size(center, Vec2::splat(btn * 3.0 + gap * 2.0 + 12.0));
    painter.rect_filled(bg_plate, CornerRadius::same(8), palette.floating_overlay_bg());
    painter.rect_stroke(
        bg_plate,
        CornerRadius::same(8),
        Stroke::new(1.0, palette.border()),
        egui::StrokeKind::Inside,
    );

    for (zone, r) in zones {
        let active = hovered == Some(zone);
        let fill = if active {
            palette.accent()
        } else {
            palette.elevated_bg()
        };
        let fg = if active {
            palette.accent_fg()
        } else {
            palette.terminal_fg()
        };
        painter.rect_filled(r, CornerRadius::same(5), fill);
        painter.rect_stroke(
            r,
            CornerRadius::same(5),
            Stroke::new(1.0, palette.border()),
            egui::StrokeKind::Inside,
        );

        // Minimal geometric glyph indicating the split/stack direction.
        let inner = r.shrink(6.0);
        let half = match zone {
            DropZone::Center => inner.shrink(2.0),
            DropZone::Left => Rect::from_min_max(inner.min, Pos2::new(inner.center().x, inner.max.y)),
            DropZone::Right => Rect::from_min_max(Pos2::new(inner.center().x, inner.min.y), inner.max),
            DropZone::Top => Rect::from_min_max(inner.min, Pos2::new(inner.max.x, inner.center().y)),
            DropZone::Bottom => Rect::from_min_max(Pos2::new(inner.min.x, inner.center().y), inner.max),
        };
        painter.rect_stroke(
            inner,
            CornerRadius::same(2),
            Stroke::new(1.0, fg),
            egui::StrokeKind::Inside,
        );
        painter.rect_filled(half, CornerRadius::same(1), fg);
    }

    hovered
}

/// Interactive splitter divider handle between two child panes.
pub fn handle_splitter(
    ui: &mut Ui,
    split_id: u64,
    dir: SplitDir,
    rect: Rect,
    ratio: &mut f32,
    total_extent: f32,
    palette: &ThemePalette,
) {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("dock_split", split_id)),
        Sense::drag(),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(match dir {
            SplitDir::Horizontal => CursorIcon::ResizeHorizontal,
            SplitDir::Vertical => CursorIcon::ResizeVertical,
        });
    }
    if resp.dragged() && total_extent > 40.0 {
        let delta = match dir {
            SplitDir::Horizontal => resp.drag_delta().x,
            SplitDir::Vertical => resp.drag_delta().y,
        };
        *ratio = (*ratio + delta / total_extent).clamp(0.15, 0.85);
    }
    let active = resp.hovered() || resp.dragged();
    let col = if active {
        palette.highlight_border()
    } else {
        palette.border()
    };
    ui.painter().rect_filled(rect, 0.0, col);
    crate::theme::paint_resize_grip(
        ui.painter(),
        rect.center(),
        dir == SplitDir::Horizontal,
        active,
        palette,
    );
}

/// Interaction results from a single custom-painted dock tab pill.
pub struct TabPillResponse {
    pub clicked: bool,
    pub drag_started: bool,
    pub dragging: bool,
    pub close_clicked: bool,
    pub response: egui::Response,
}

/// Fixed width for every dock tab pill so tab strips stay visually uniform.
pub const TAB_FIXED_WIDTH: f32 = 196.0;

/// Uniform height for docked tab strips, Welcome header bar, and detached window tab bars.
pub const TAB_BAR_HEIGHT: f32 = 38.0;

/// Split `rect` into `(header_rect, body_rect)` and paint the unified tab-bar surface
/// fill and crisp 1px bottom border separator.
pub fn paint_tab_bar_chrome(ui: &mut Ui, rect: Rect, palette: &ThemePalette) -> (Rect, Rect) {
    let header_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.max.x, (rect.min.y + TAB_BAR_HEIGHT).min(rect.max.y)),
    );
    let body_rect = Rect::from_min_max(Pos2::new(rect.min.x, header_rect.max.y), rect.max);

    ui.painter()
        .rect_filled(header_rect, 0.0, palette.surface_bg());
    ui.painter().line_segment(
        [
            Pos2::new(header_rect.min.x, header_rect.max.y - 0.5),
            Pos2::new(header_rect.max.x, header_rect.max.y - 0.5),
        ],
        Stroke::new(1.0, palette.border()),
    );
    (header_rect, body_rect)
}

/// Truncate `text` with `"..."` if its rendered width exceeds `max_width`.
fn truncate_text_to_width(
    painter: &egui::Painter,
    text: &str,
    font_id: &egui::FontId,
    color: Color32,
    max_width: f32,
) -> (String, bool) {
    let full = painter.layout_no_wrap(text.to_string(), font_id.clone(), color);
    if full.size().x <= max_width {
        return (text.to_string(), false);
    }
    let ellipsis = "...";
    let ellipsis_w = painter
        .layout_no_wrap(ellipsis.to_string(), font_id.clone(), color)
        .size()
        .x;
    let budget = (max_width - ellipsis_w).max(0.0);
    let mut fit = full.cursor_from_pos(Vec2::new(budget, 0.0)).index.0;
    while fit > 0
        && full
            .pos_from_cursor(egui::text::CCursor::new(fit))
            .min
            .x
            > budget
    {
        fit -= 1;
    }
    let byte_end = text
        .char_indices()
        .nth(fit)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(byte_end + ellipsis.len());
    out.push_str(&text[..byte_end]);
    out.push_str(ellipsis);
    (out, true)
}

/// Paint a crisp, fixed-width, pixel-aligned tab pill with pointing-hand hover cursor
/// (never text-select), centered status dot, `Mud Name > Character Name` with individual
/// max-width ellipsis truncation, optional unread badge, and `×` close button.
#[allow(clippy::too_many_arguments)]
pub fn draw_tab_pill(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    dot: Option<Color32>,
    unread: usize,
    is_active: bool,
    is_dragging: bool,
    palette: &ThemePalette,
) -> TabPillResponse {
    let font_id = egui::FontId::proportional(13.0);
    let fg = if is_active {
        palette.terminal_fg()
    } else {
        palette.muted_fg()
    };

    let pad_x = 9.0f32;
    let gap = 6.0f32;
    let unread_galley = if unread > 0 && !is_active {
        Some(ui.painter().layout_no_wrap(
            unread.to_string(),
            egui::FontId::proportional(11.0),
            palette.terminal_fg(),
        ))
    } else {
        None
    };
    let unread_w = unread_galley
        .as_ref()
        .map_or(0.0, |g| g.size().x + 10.0 + gap);
    let close_size = 16.0f32;
    let pill_h = 26.0f32;
    let total_w = TAB_FIXED_WIDTH;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, pill_h), Sense::hover());
    let close_rect = Rect::from_center_size(
        Pos2::new(rect.max.x - 6.0 - close_size * 0.5, rect.center().y),
        Vec2::splat(close_size),
    );
    let body_rect = Rect::from_min_max(rect.min, Pos2::new(close_rect.min.x - 2.0, rect.max.y));

    let body_resp = ui
        .interact(
            body_rect,
            ui.scope_id().with((&id_salt, "body")),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(if is_dragging {
            CursorIcon::Grabbing
        } else {
            CursorIcon::PointingHand
        });
    let close_resp = ui
        .interact(
            close_rect,
            ui.scope_id().with((&id_salt, "close")),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);

    let hovered = body_resp.hovered() || close_resp.hovered();
    let fill = if is_active {
        palette.elevated_bg()
    } else if hovered {
        palette.hover_bg()
    } else {
        palette.panel_bg()
    };
    let stroke_col = if is_active || hovered {
        palette.highlight_border()
    } else {
        palette.border()
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, stroke_col),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.min.x + pad_x;
    let cy = rect.center().y;

    if let Some(col) = dot {
        painter.circle_filled(Pos2::new(x + 3.5, cy), 3.5, col);
        x += 7.0 + gap;
    }

    let text_budget = (close_rect.min.x - x - unread_w - 4.0).max(24.0);
    let was_truncated = if let Some((mud_part, char_part)) = label.split_once(" > ") {
        let sep_galley =
            painter.layout_no_wrap(" > ".to_string(), font_id.clone(), palette.muted_fg());
        let sep_w = sep_galley.size().x;
        let half_budget = ((text_budget - sep_w) * 0.5).max(16.0);

        let (mud_str, mud_trunc) =
            truncate_text_to_width(painter, mud_part, &font_id, fg, half_budget);
        let (char_str, char_trunc) =
            truncate_text_to_width(painter, char_part, &font_id, fg, half_budget);

        let mud_g = painter.layout_no_wrap(mud_str, font_id.clone(), fg);
        let char_g = painter.layout_no_wrap(char_str, font_id.clone(), fg);

        painter.galley(
            Pos2::new(x, (cy - mud_g.size().y * 0.5).round()),
            mud_g.clone(),
            fg,
        );
        x += mud_g.size().x;

        painter.galley(
            Pos2::new(x, (cy - sep_galley.size().y * 0.5).round()),
            sep_galley,
            palette.muted_fg(),
        );
        x += sep_w;

        painter.galley(
            Pos2::new(x, (cy - char_g.size().y * 0.5).round()),
            char_g,
            fg,
        );
        mud_trunc || char_trunc
    } else {
        let (txt_str, trunc) = truncate_text_to_width(painter, label, &font_id, fg, text_budget);
        let galley = painter.layout_no_wrap(txt_str, font_id, fg);
        painter.galley(
            Pos2::new(x, (cy - galley.size().y * 0.5).round()),
            galley,
            fg,
        );
        trunc
    };

    if let Some(ug) = unread_galley {
        let badge_w = ug.size().x + 10.0;
        let badge_r = Rect::from_center_size(
            Pos2::new(close_rect.min.x - 4.0 - badge_w * 0.5, cy),
            Vec2::new(badge_w, 16.0),
        );
        painter.rect_filled(badge_r, CornerRadius::same(4), palette.surface_bg());
        painter.rect_stroke(
            badge_r,
            CornerRadius::same(4),
            Stroke::new(1.0, palette.border()),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(
                badge_r.center().x - ug.size().x * 0.5,
                (badge_r.center().y - ug.size().y * 0.5).round(),
            ),
            ug,
            palette.terminal_fg(),
        );
    }

    if close_resp.hovered() {
        painter.rect_filled(close_rect, CornerRadius::same(3), palette.hover_bg());
    }
    let x_col = if close_resp.hovered() {
        palette.terminal_fg()
    } else {
        palette.muted_fg()
    };
    let c = close_rect.center();
    let d = 3.5f32;
    painter.line_segment(
        [Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)],
        Stroke::new(1.3, x_col),
    );
    painter.line_segment(
        [Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)],
        Stroke::new(1.3, x_col),
    );

    let body_resp = if was_truncated {
        body_resp.on_hover_text(label)
    } else {
        body_resp
    };

    TabPillResponse {
        clicked: body_resp.clicked(),
        drag_started: body_resp.drag_started(),
        dragging: body_resp.dragged(),
        close_clicked: close_resp.clicked() || body_resp.middle_clicked(),
        response: body_resp,
    }
}
