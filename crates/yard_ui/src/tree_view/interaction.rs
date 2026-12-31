use super::{RowKind, TreeView, VisibleRow};
use crate::{
    Menu, Reveal, RowMenu, Space,
    menu::{attach_context_menu, control_click, has_open_menu},
    scroll::reveal_row_bounds,
    theming::tree_view_keys::{
        ActivateTreeNode, KEY_CONTEXT, MoveTreeCursor, Movement, ResetTreeSearch,
        SelectAllTreeNodes, SelectTreeNode,
    },
};
use gpui::{
    App, Bounds, ClickEvent, Context, Div, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, KeyDownEvent, Pixels, Stateful, WeakEntity, Window,
};
use std::{
    collections::HashSet,
    hash::Hash,
    rc::Rc,
    time::{Duration, Instant},
};

const SEARCH_TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeSelectionMode {
    #[default]
    None,
    Single,
    Multiple,
}

#[derive(Clone, Debug)]
pub enum TreeViewEvent<Id> {
    ActiveChanged {
        id: Option<Id>,
    },
    SelectionChanged {
        selected_ids: HashSet<Id>,
        active_id: Option<Id>,
    },
    ExpandedChanged {
        id: Id,
        expanded: bool,
    },
    Activated {
        id: Id,
    },
    ChildrenLoaded {
        id: Id,
        count: usize,
    },
    LoadFailed {
        id: Id,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ActiveRow<Id> {
    Node(Id),
    Retry(Id),
}

impl<Id> ActiveRow<Id> {
    pub(super) fn owner(&self) -> &Id {
        match self {
            Self::Node(id) | Self::Retry(id) => id,
        }
    }

    fn node_id(&self) -> Option<&Id> {
        match self {
            Self::Node(id) => Some(id),
            Self::Retry(_) => None,
        }
    }
}

impl<Id: Clone> VisibleRow<Id> {
    pub(super) fn node_id(&self) -> Option<&Id> {
        (self.kind == RowKind::Node).then_some(&self.id)
    }

    fn active_row(&self) -> Option<ActiveRow<Id>> {
        match self.kind {
            RowKind::Node => Some(ActiveRow::Node(self.id.clone())),
            RowKind::Error => Some(ActiveRow::Retry(self.id.clone())),
            RowKind::Loading => None,
        }
    }
}

pub(super) struct Selection<Id> {
    mode: TreeSelectionMode,
    pub(super) active: Option<ActiveRow<Id>>,
    anchor: Option<Id>,
    pub(super) selected: HashSet<Id>,
    search: String,
    last_typed: Option<Instant>,
}

impl<Id> Default for Selection<Id> {
    fn default() -> Self {
        Self {
            mode: TreeSelectionMode::None,
            active: None,
            anchor: None,
            selected: HashSet::new(),
            search: String::new(),
            last_typed: None,
        }
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Replace,
    Toggle,
    Extend,
}

impl<Id: 'static, Data: 'static> Focusable for TreeView<Id, Data> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<Id: 'static, Data: 'static> EventEmitter<TreeViewEvent<Id>> for TreeView<Id, Data> {}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    pub fn with_selection_mode(mut self, mode: TreeSelectionMode) -> Self {
        self.selection.mode = mode;
        self
    }

    /// Builds a menu for a node from an empty menu. Loading and retry rows have no menu.
    pub fn with_row_menu(
        mut self,
        build: impl Fn(Menu, &RowMenu<Id>, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.row_menu = Some(Rc::new(build));
        self
    }

    pub(super) fn selection_mode(&self) -> TreeSelectionMode {
        self.selection.mode
    }

    pub fn active_id(&self) -> Option<&Id> {
        self.selection.active.as_ref().and_then(ActiveRow::node_id)
    }

    /// Makes a visible node active, keeping the current selection.
    pub fn set_active(&mut self, id: &Id, reveal: Reveal, cx: &mut Context<Self>) {
        if let Some(&index) = self.visible_indices.get(id) {
            self.move_to(index, false, reveal, cx);
        }
    }

    pub fn active_depth(&self) -> Option<usize> {
        self.active_index().map(|index| self.visible[index].depth)
    }

    pub fn selected_ids(&self) -> &HashSet<Id> {
        &self.selection.selected
    }

    pub(super) fn active_index(&self) -> Option<usize> {
        let active = self.selection.active.as_ref()?;
        let index = *self.visible_indices.get(active.owner())?;
        match active {
            ActiveRow::Node(_) => Some(index),
            ActiveRow::Retry(_) => self
                .visible
                .get(index + 1)
                .filter(|row| row.kind == RowKind::Error)
                .map(|_| index + 1),
        }
    }

    fn set_active_row(
        &mut self,
        active: Option<ActiveRow<Id>>,
        reveal: Reveal,
        cx: &mut Context<Self>,
    ) {
        if self.selection.active != active {
            let id = active.as_ref().and_then(ActiveRow::node_id);
            if self.active_id() != id {
                tracing::trace!("tree active changed");
                cx.emit(TreeViewEvent::ActiveChanged { id: id.cloned() });
            }
            self.selection.active = active;
            cx.notify();
        }
        if reveal == Reveal::Nearest
            && let Some(index) = self.active_index()
        {
            tracing::trace!(index, ?reveal, "tree reveal requested");
            self.scroll_to_row(index, cx);
        }
    }

    fn move_to(&mut self, index: usize, extend: bool, reveal: Reveal, cx: &mut Context<Self>) {
        let Some(active) = self.visible[index].active_row() else {
            return;
        };
        if extend
            && self.selection.mode == TreeSelectionMode::Multiple
            && let ActiveRow::Node(id) = active
        {
            self.select_node(id, Gesture::Extend, reveal, cx);
        } else {
            self.set_active_row(Some(active), reveal, cx);
        }
    }

    pub(super) fn reconcile_selection(
        &mut self,
        fallback: Option<&Id>,
        previous_index: Option<usize>,
        reveal: Reveal,
        cx: &mut Context<Self>,
    ) {
        if self.selection.active.is_some() && self.active_index().is_none() {
            let nearest = fallback
                .filter(|id| self.visible_indices.contains_key(*id))
                .or_else(|| {
                    let last = self.visible.len().checked_sub(1)?;
                    let index = previous_index.unwrap_or(0).min(last);
                    self.visible[..=index]
                        .iter()
                        .rev()
                        .find_map(VisibleRow::node_id)
                });
            self.set_active_row(nearest.cloned().map(ActiveRow::Node), reveal, cx);
        } else if self.selection.active.is_none()
            && self.focused
            && let Some(id) = self.visible_id_at(0).cloned()
        {
            self.set_active_row(Some(ActiveRow::Node(id)), Reveal::Keep, cx);
        }
        if self
            .selection
            .anchor
            .as_ref()
            .is_some_and(|id| !self.visible_indices.contains_key(id))
        {
            self.selection.anchor = None;
        }
        let old_count = self.selection.selected.len();
        self.selection
            .selected
            .retain(|id| self.visible_indices.contains_key(id));
        if self.selection.selected.len() != old_count {
            self.emit_selection(cx);
        }
    }

    fn select_node(&mut self, id: Id, gesture: Gesture, reveal: Reveal, cx: &mut Context<Self>) {
        let index = self.visible_indices[&id];
        let anchor = self
            .selection
            .anchor
            .as_ref()
            .and_then(|id| self.visible_indices.get(id).copied())
            .or_else(|| {
                self.selection
                    .active
                    .as_ref()
                    .map(|row| self.visible_indices[row.owner()])
            })
            .unwrap_or(index);
        self.set_active_row(Some(ActiveRow::Node(id.clone())), reveal, cx);
        let gesture = match self.selection.mode {
            TreeSelectionMode::None => return,
            TreeSelectionMode::Single => Gesture::Replace,
            TreeSelectionMode::Multiple => gesture,
        };
        match gesture {
            Gesture::Replace => {
                self.selection.anchor = Some(id.clone());
                self.replace_selection(HashSet::from([id]), cx);
            }
            Gesture::Toggle => {
                self.selection.anchor = Some(id.clone());
                if !self.selection.selected.remove(&id) {
                    self.selection.selected.insert(id);
                }
                self.emit_selection(cx);
            }
            Gesture::Extend => {
                self.selection.anchor = self.visible_id_at(anchor).cloned();
                let selected = self.visible[index.min(anchor)..=index.max(anchor)]
                    .iter()
                    .filter_map(VisibleRow::node_id)
                    .cloned()
                    .collect();
                self.replace_selection(selected, cx);
            }
        }
    }

    fn replace_selection(&mut self, selected: HashSet<Id>, cx: &mut Context<Self>) {
        if self.selection.selected != selected {
            self.selection.selected = selected;
            self.emit_selection(cx);
        }
    }

    fn emit_selection(&self, cx: &mut Context<Self>) {
        tracing::trace!(
            count = self.selection.selected.len(),
            "tree selection changed"
        );
        cx.emit(TreeViewEvent::SelectionChanged {
            selected_ids: self.selection.selected.clone(),
            active_id: self.active_id().cloned(),
        });
        cx.notify();
    }

    pub(super) fn context_menu(
        tree: &WeakEntity<Self>,
        pointer_row: Option<&Id>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(Menu, Option<Bounds<Pixels>>)> {
        let tree = tree.upgrade()?;
        let (build, target) = tree.update(cx, |tree, cx| {
            let build = tree.row_menu.clone()?;
            let index = match pointer_row {
                Some(id) => *tree.visible_indices.get(id)?,
                None => tree.active_index().unwrap_or(0),
            };
            let row = tree.visible_id_at(index)?.clone();
            tree.focus.focus(window, cx);
            tree.reset_search();
            let rows = if tree.selected_ids().contains(&row) {
                tree.set_active(&row, Reveal::Keep, cx);
                tree.selected_ids().clone()
            } else {
                tree.select_node(row.clone(), Gesture::Replace, Reveal::Keep, cx);
                HashSet::from([row.clone()])
            };
            Some((build, RowMenu { row, rows }))
        })?;
        let menu = target.build(Menu::new("tree-view-context-menu"), &build, window, cx)?;
        if pointer_row.is_some() {
            return Some((menu, None));
        }
        let view = tree.read(cx);
        let index = *view.visible_indices.get(&target.row)?;
        tracing::trace!(index, reveal = ?Reveal::Nearest, "tree reveal requested");
        let height = Space::S24.px(window, cx);
        let bounds = reveal_row_bounds(&view.scroll, index, view.visible_count(), height);
        cx.notify(tree.entity_id());
        Some((menu, Some(bounds)))
    }

    pub(super) fn is_menu_click(&self, event: &ClickEvent, window: &Window, cx: &App) -> bool {
        control_click(event) && (self.row_menu.is_some() || has_open_menu(window, cx))
    }

    pub(super) fn click_node(
        &mut self,
        id: &Id,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.standard_click()
            || self.is_menu_click(event, window, cx)
            || !self.visible_indices.contains_key(id)
        {
            return;
        }
        self.focus.focus(window, cx);
        self.reset_search();
        let modifiers = event.modifiers();
        let toggle = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };
        let gesture = if modifiers.shift {
            Gesture::Extend
        } else if toggle {
            Gesture::Toggle
        } else {
            Gesture::Replace
        };
        self.select_node(id.clone(), gesture, Reveal::Nearest, cx);
        if event.click_count() == 2 {
            if self.locations[id].is_branch {
                self.toggle_expanded(id, cx);
            } else {
                self.activate_node(id, "click", cx);
            }
        }
    }

    fn activate_node(&self, id: &Id, via: &'static str, cx: &mut Context<Self>) {
        let _span =
            tracing::info_span!("tree-activate", depth = self.locations[id].depth, via).entered();
        cx.emit(TreeViewEvent::Activated { id: id.clone() });
        tracing::debug!("tree node activated");
    }

    fn ensure_keyboard_active(&mut self, cx: &mut Context<Self>) {
        // Programmatic focus can precede the first keyboard input.
        if self.selection.active.is_none() && !self.visible.is_empty() {
            self.move_to(0, false, Reveal::Nearest, cx);
        }
    }

    fn move_cursor(&mut self, action: &MoveTreeCursor, window: &Window, cx: &mut Context<Self>) {
        self.reset_search();
        let Some(last) = self.visible.len().checked_sub(1) else {
            return;
        };
        self.ensure_keyboard_active(cx);
        let index = self
            .active_index()
            .expect("a nonempty tree has an active row");
        let id = self.visible[index].id.clone();
        let can_move_to = |index: usize| match self.visible[index].kind {
            RowKind::Node => true,
            RowKind::Error => !action.extend,
            RowKind::Loading => false,
        };
        let step = |target: usize, backwards| {
            if backwards {
                (0..=target).rev().find(|&i| can_move_to(i))
            } else {
                (target..=last)
                    .find(|&i| can_move_to(i))
                    .or_else(|| (index..target).rev().find(|&i| can_move_to(i)))
            }
        };
        let page = || {
            let height = self.scroll.0.borrow().base_handle.bounds().size.height;
            (height / Space::S24.px(window, cx)).floor().max(1.) as usize
        };
        let target = match action.movement {
            Movement::Up => step(index.saturating_sub(1), true),
            Movement::Down => step((index + 1).min(last), false),
            Movement::PageUp => step(index.saturating_sub(page()), true),
            Movement::PageDown => step(index.saturating_add(page()).min(last), false),
            Movement::First => Some(0),
            Movement::Last => Some(self.last_node_index()),
            Movement::Left if self.visible[index].kind == RowKind::Error => {
                self.visible_indices.get(&id).copied()
            }
            Movement::Left if self.is_expanded(&id) => {
                self.collapse(&id, cx);
                None
            }
            Movement::Left => self.locations[&id]
                .parent
                .as_ref()
                .map(|parent| self.visible_indices[parent]),
            Movement::Right if self.visible[index].kind == RowKind::Node => {
                if !self.is_expanded(&id) {
                    self.expand(&id, cx);
                    None
                } else {
                    (index + 1..self.visible.len())
                        .take_while(|&child| self.visible[child].depth > self.visible[index].depth)
                        .find(|&child| can_move_to(child))
                }
            }
            Movement::Right => None,
        };
        if let Some(target) = target {
            self.move_to(target, action.extend, Reveal::Nearest, cx);
        }
    }

    fn last_node_index(&self) -> usize {
        self.visible
            .iter()
            .rposition(|row| row.kind == RowKind::Node)
            .expect("a nonempty tree has nodes")
    }

    fn expand_siblings(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id() else { return };
        let location = &self.locations[id];
        let siblings = match &location.parent {
            Some(parent) => self.node_at_path(&self.node_path(parent)).children.nodes(),
            None => &self.roots,
        };
        let closed: Vec<_> = siblings
            .iter()
            .filter(|node| self.locations[&node.id].is_branch && !self.is_expanded(&node.id))
            .map(|node| node.id.clone())
            .collect();
        let _span = tracing::info_span!(
            "tree-expand-siblings",
            depth = location.depth,
            expanded = closed.len()
        )
        .entered();
        if !closed.is_empty() {
            for id in closed {
                self.expand_branch(&id, cx);
            }
            self.rebuild_visible(None, Reveal::Keep, cx);
        }
        tracing::debug!("sibling nodes expanded");
    }

    fn reset_search(&mut self) {
        self.selection.search.clear();
        self.selection.last_typed = None;
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control
            || key.modifiers.alt
            || key.modifiers.platform
            || key.modifiers.function
        {
            return;
        }
        let Some(text) = key
            .key_char
            .as_deref()
            .or_else(|| (key.key == "*").then_some("*"))
            .filter(|text| {
                !text.is_empty()
                    && text
                        .chars()
                        .all(|ch| !ch.is_control() && !ch.is_whitespace())
            })
        else {
            return;
        };
        cx.stop_propagation();
        self.ensure_keyboard_active(cx);
        if text == "*" {
            self.reset_search();
            self.expand_siblings(cx);
            return;
        }

        let now = cx.background_executor().now();
        if self
            .selection
            .last_typed
            .is_some_and(|last| now.duration_since(last) >= SEARCH_TIMEOUT)
        {
            self.reset_search();
        }
        self.selection.last_typed = Some(now);
        let lower = text.to_lowercase();
        let prefix = &mut self.selection.search;
        if *prefix != lower || text.chars().count() != 1 {
            prefix.push_str(&lower);
        }
        let start = self.active_index().map_or(0, |index| index + 1);
        let prefix = &self.selection.search;
        let matching = (start..self.visible.len()).chain(0..start).find(|&index| {
            self.visible_id_at(index)
                .is_some_and(|id| self.locations[id].search_label.starts_with(prefix))
        });
        if let Some(index) = matching {
            tracing::trace!("tree type-to-find matched");
            self.move_to(index, false, Reveal::Nearest, cx);
        }
    }

    pub(super) fn interactive_root(
        &mut self,
        root: Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.focus_subscriptions.is_none() {
            self.focus_subscriptions = Some([
                cx.on_focus(&self.focus, window, |tree, window, cx| {
                    tree.focused = true;
                    if window.last_input_was_keyboard() && !tree.visible.is_empty() {
                        tree.move_to(tree.active_index().unwrap_or(0), false, Reveal::Nearest, cx);
                    }
                    cx.notify();
                }),
                cx.on_focus_out(&self.focus, window, |tree, _, _, cx| {
                    tree.focused = false;
                    tree.reset_search();
                    cx.notify();
                }),
            ]);
        }
        let root = if self.row_menu.is_some() {
            let tree = cx.weak_entity();
            attach_context_menu(root, true, move |position, window, cx| {
                // Node rows handled their pointer events. Leave empty space and placeholders inert.
                cx.stop_propagation();
                if position.is_some() {
                    return None;
                }
                Self::context_menu(&tree, None, window, cx)
            })
        } else {
            root
        };
        root.track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|tree, action: &MoveTreeCursor, window, cx| {
                cx.stop_propagation();
                tree.move_cursor(action, window, cx);
            }))
            .on_action(cx.listener(|tree, _: &ActivateTreeNode, _, cx| {
                cx.stop_propagation();
                tree.ensure_keyboard_active(cx);
                if let Some(active) = tree.selection.active.clone() {
                    match active {
                        ActiveRow::Node(id) => tree.activate_node(&id, "key", cx),
                        ActiveRow::Retry(id) => tree.reload_children(&id, cx),
                    }
                }
            }))
            .on_action(cx.listener(|tree, _: &SelectTreeNode, _, cx| {
                cx.stop_propagation();
                tree.ensure_keyboard_active(cx);
                if let Some(active) = tree.selection.active.clone() {
                    match active {
                        ActiveRow::Node(id) => {
                            tree.select_node(id, Gesture::Toggle, Reveal::Nearest, cx)
                        }
                        ActiveRow::Retry(id) => tree.reload_children(&id, cx),
                    }
                }
            }))
            .on_action(cx.listener(|tree, _: &ResetTreeSearch, _, cx| {
                cx.stop_propagation();
                tree.reset_search();
            }))
            .on_action(cx.listener(|tree, _: &SelectAllTreeNodes, _, cx| {
                cx.stop_propagation();
                if tree.selection.mode == TreeSelectionMode::Multiple {
                    let selected = tree
                        .visible
                        .iter()
                        .filter_map(VisibleRow::node_id)
                        .cloned()
                        .collect();
                    tree.replace_selection(selected, cx);
                }
            }))
            .on_key_down(cx.listener(|tree, event, _, cx| tree.key_down(event, cx)))
    }
}
