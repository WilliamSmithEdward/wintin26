//! Recursive split-pane dock tree with draggable, stackable tabs, draggable
//! splitters, and a 5-way drop compass (Center / Left / Right / Top / Bottom).

use crate::theme::ThemePalette;
use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};

/// Any tab that can live inside a dock pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabId {
    Session(u64),
    ChildWindow(usize),
    Profiles,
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

/// Paint the 5-way drag compass centered inside `pane_rect` and return whichever zone
/// the pointer is currently hovering over.
pub fn paint_five_way_compass(
    ui: &Ui,
    pane_rect: Rect,
    pointer: Pos2,
    palette: &ThemePalette,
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

    let hovered = zones
        .iter()
        .find(|(_, r)| r.contains(pointer))
        .map(|(z, _)| *z);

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
        painter.rect_filled(
            preview,
            CornerRadius::same(6),
            Color32::from_rgba_unmultiplied(230, 230, 236, 26),
        );
        painter.rect_stroke(
            preview,
            CornerRadius::same(6),
            Stroke::new(1.5, palette.muted_fg()),
            egui::StrokeKind::Inside,
        );
    }

    // Draw the 5-way compass buttons.
    let bg_plate = Rect::from_center_size(center, Vec2::splat(btn * 3.0 + gap * 2.0 + 12.0));
    painter.rect_filled(
        bg_plate,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(20, 20, 23, 220),
    );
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
    let col = if resp.hovered() || resp.dragged() {
        palette.muted_fg()
    } else {
        palette.border()
    };
    ui.painter().rect_filled(rect, 0.0, col);
}
