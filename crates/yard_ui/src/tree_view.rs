//! Wraps Zed's indent guide decoration from `ui` (GPL-3.0-or-later).

mod accessibility;
mod interaction;
mod loading;

pub use interaction::{TreeSelectionMode, TreeViewEvent};
pub use loading::TreeLoader;

use interaction::{ActiveRow, Selection};
use loading::{CompletedLoad, LoadState};

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    hash::Hash,
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, Context, Edges, ElementId, Empty, FocusHandle, InteractiveElement,
    IntoElement, ListSizingBehavior, Overflow, ParentElement, Pixels, Point, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListDecoration, UniformListScrollHandle, Window, canvas, div, point, px, quad, size,
    uniform_list,
};
use ui::{FluentBuilder, IndentGuideColors, RenderedIndentGuide, WithScrollbar, indent_guides};

use crate::{
    Icon, IconName, IconSize, Label, Reveal, ScrollAxes, Space, TextColor, color, h_flex,
    scroll::{UniformAnchor, scroll_wheel_step, scrollbars},
};

/// A node with an ID unique across the entire tree.
pub struct TreeNode<Id, Data = ()> {
    pub id: Id,
    pub label: SharedString,
    pub data: Data,
    pub children: TreeChildren<Id, Data>,
}

pub enum TreeChildren<Id, Data = ()> {
    Leaf,
    /// A branch whose children are known. The branch can be empty.
    Loaded(Vec<TreeNode<Id, Data>>),
    /// A branch whose children are requested when it is expanded.
    Lazy,
}

impl<Id, Data> TreeChildren<Id, Data> {
    fn nodes(&self) -> &[TreeNode<Id, Data>] {
        match self {
            Self::Leaf | Self::Lazy => &[],
            Self::Loaded(nodes) => nodes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeViewError {
    DuplicateNodeId,
    UnknownParent,
}

impl fmt::Display for TreeViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DuplicateNodeId => "tree node IDs must be unique",
            Self::UnknownParent => "tree parent does not exist",
        })
    }
}

impl std::error::Error for TreeViewError {}

/// State provided to the custom row content renderer.
#[derive(Clone, Copy, Debug)]
pub struct TreeRowContext {
    pub depth: usize,
    pub is_expanded: bool,
    pub is_loading: bool,
    pub is_selected: bool,
    pub is_active: bool,
    pub is_focused: bool,
}

struct NodeLocation<Id> {
    // Retained across model updates so an AccessKit ID keeps referring to the same row.
    element_key: u64,
    parent: Option<Id>,
    sibling_index: usize,
    depth: usize,
    is_branch: bool,
    is_lazy: bool,
    search_label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Node,
    Loading,
    Error,
}

struct VisibleRow<Id> {
    id: Id,
    depth: usize,
    kind: RowKind,
}

type NodeRenderer<Id, Data> =
    dyn Fn(&TreeNode<Id, Data>, TreeRowContext, &mut Window, &mut App) -> AnyElement;

/// A virtualized tree with fixed-height rows and expansion tracked by node ID.
pub struct TreeView<Id, Data = ()> {
    id: ElementId,
    aria_label: Option<SharedString>,
    roots: Vec<TreeNode<Id, Data>>,
    locations: HashMap<Id, NodeLocation<Id>>,
    next_element_key: u64,
    expanded: HashSet<Id>,
    visible: Vec<VisibleRow<Id>>,
    visible_indices: HashMap<Id, usize>,
    loader: Option<TreeLoader<Id, Data>>,
    loads: HashMap<Id, LoadState>,
    next_generation: u64,
    queued_loads: BTreeMap<u64, Id>,
    running_loads: usize,
    completed_loads: Vec<CompletedLoad<Id, Data>>,
    load_frame: Option<(u64, Subscription)>,
    selection: Selection<Id>,
    focus: FocusHandle,
    focused: bool,
    focus_subscriptions: Option<[Subscription; 2]>,
    renderer: Option<Box<NodeRenderer<Id, Data>>>,
    empty_text: Option<SharedString>,
    show_indent_guides: bool,
    scroll: UniformListScrollHandle,
    built: Rc<RefCell<Range<usize>>>,
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    pub fn new(
        id: impl Into<ElementId>,
        roots: Vec<TreeNode<Id, Data>>,
        cx: &mut Context<Self>,
    ) -> Result<Self, TreeViewError> {
        let mut tree = Self {
            id: id.into(),
            aria_label: None,
            roots: Vec::new(),
            locations: HashMap::new(),
            next_element_key: 1,
            expanded: HashSet::new(),
            visible: Vec::new(),
            visible_indices: HashMap::new(),
            loader: None,
            loads: HashMap::new(),
            next_generation: 0,
            queued_loads: BTreeMap::new(),
            running_loads: 0,
            completed_loads: Vec::new(),
            load_frame: None,
            selection: Selection::default(),
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            focused: false,
            focus_subscriptions: None,
            renderer: None,
            empty_text: None,
            show_indent_guides: true,
            scroll: UniformListScrollHandle::new(),
            built: Rc::default(),
        };
        tree.set_roots(roots, cx)?;
        Ok(tree)
    }

    /// Replaces the default label with display content. Rows hold no focusable controls.
    pub fn render_node(
        mut self,
        renderer: impl Fn(&TreeNode<Id, Data>, TreeRowContext, &mut Window, &mut App) -> AnyElement
        + 'static,
    ) -> Self {
        self.renderer = Some(Box::new(renderer));
        self
    }

    pub fn set_roots(
        &mut self,
        roots: Vec<TreeNode<Id, Data>>,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeViewError> {
        let _span = tracing::info_span!("tree-set-roots", roots = roots.len()).entered();
        let mut next_element_key = self.next_element_key;
        let locations = index_nodes(&roots, None, 0, &self.locations, &mut next_element_key)
            .map_err(duplicate_refused)?;
        self.next_element_key = next_element_key;
        self.clear_loads();
        self.roots = roots;
        self.locations = locations;
        self.retain_expanded_branches();
        self.rebuild_visible(None, Reveal::Keep, cx);
        tracing::debug!("tree roots set");
        Ok(())
    }

    pub fn set_children(
        &mut self,
        parent: &Id,
        children: Vec<TreeNode<Id, Data>>,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeViewError> {
        let Some(location) = self.locations.get(parent) else {
            return Err(TreeViewError::UnknownParent);
        };
        let _span = tracing::info_span!(
            "tree-set-children",
            depth = location.depth,
            children = children.len()
        )
        .entered();
        self.replace_children(parent, children)
            .map_err(duplicate_refused)?;
        if self.visible_indices.contains_key(parent) && self.is_expanded(parent) {
            self.rebuild_visible(Some(parent), Reveal::Keep, cx);
        } else if self.visible_indices.contains_key(parent) {
            cx.notify();
        }
        self.pump_loads(cx);
        tracing::debug!("tree children set");
        Ok(())
    }

    fn replace_children(
        &mut self,
        parent: &Id,
        children: Vec<TreeNode<Id, Data>>,
    ) -> Result<(), TreeViewError> {
        let mut next_element_key = self.next_element_key;
        let incoming = index_nodes(
            &children,
            Some(parent),
            self.locations[parent].depth + 1,
            &self.locations,
            &mut next_element_key,
        )?;
        let path = self.node_path(parent);
        let old_ids: HashSet<_> = descendants(self.node_at_path(&path).children.nodes())
            .map(|node| node.id.clone())
            .collect();
        if incoming
            .keys()
            .any(|id| self.locations.contains_key(id) && !old_ids.contains(id))
        {
            return Err(TreeViewError::DuplicateNodeId);
        }

        self.remove_load(parent);
        for id in &old_ids {
            self.remove_load(id);
        }

        let mut siblings = &mut self.roots;
        let (&target, ancestors) = path.split_first().expect("nonempty node path");
        for &index in ancestors.iter().rev() {
            match &mut siblings[index].children {
                TreeChildren::Loaded(children) => siblings = children,
                TreeChildren::Leaf | TreeChildren::Lazy => unreachable!("an ancestor has children"),
            }
        }
        siblings[target].children = TreeChildren::Loaded(children);
        for id in old_ids {
            self.locations.remove(&id);
            if !incoming.get(&id).is_some_and(|location| location.is_branch) {
                self.expanded.remove(&id);
            }
        }
        self.locations
            .get_mut(parent)
            .expect("indexed parent")
            .is_branch = true;
        self.next_element_key = next_element_key;
        self.locations.extend(incoming);
        Ok(())
    }

    pub fn is_expanded(&self, id: &Id) -> bool {
        self.expanded.contains(id)
    }

    pub fn expand(&mut self, id: &Id, cx: &mut Context<Self>) {
        if self.expand_branch(id, cx) && self.visible_indices.contains_key(id) {
            self.rebuild_visible(None, Reveal::Keep, cx);
        }
    }

    fn expand_branch(&mut self, id: &Id, cx: &mut Context<Self>) -> bool {
        let Some(location) = self.locations.get(id) else {
            return false;
        };
        if !location.is_branch || self.is_expanded(id) {
            return false;
        }
        let lazy = self.needs_load(id);
        let _span = tracing::info_span!("tree-expand", depth = location.depth, lazy).entered();
        self.expanded.insert(id.clone());
        if lazy {
            self.request_load(id, cx);
        }
        cx.emit(TreeViewEvent::ExpandedChanged {
            id: id.clone(),
            expanded: true,
        });
        tracing::debug!("tree node expanded");
        true
    }

    pub fn collapse(&mut self, id: &Id, cx: &mut Context<Self>) {
        if !self.is_expanded(id) {
            return;
        }
        let depth = self.locations[id].depth;
        let visible_index = self.visible_indices.get(id).copied();
        let hidden_rows = visible_index.map_or(0, |index| {
            self.visible[index + 1..]
                .iter()
                .take_while(|row| row.depth > depth)
                .count()
        });
        let _span = tracing::info_span!("tree-collapse", depth, hidden_rows).entered();
        self.expanded.remove(id);
        self.cancel_branch_loads(id);
        cx.emit(TreeViewEvent::ExpandedChanged {
            id: id.clone(),
            expanded: false,
        });
        if visible_index.is_some() {
            self.rebuild_visible(Some(id), Reveal::Nearest, cx);
        }
        self.pump_loads(cx);
        tracing::debug!("tree node collapsed");
    }

    pub fn toggle_expanded(&mut self, id: &Id, cx: &mut Context<Self>) {
        if self.is_expanded(id) {
            self.collapse(id, cx);
        } else {
            self.expand(id, cx);
        }
    }

    /// Opens every known branch, starting lazy loads through the usual queue.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        let _span = tracing::info_span!("tree-expand-all").entered();
        let branches: Vec<_> = descendants(&self.roots)
            .filter(|node| !matches!(node.children, TreeChildren::Leaf))
            .map(|node| node.id.clone())
            .collect();
        let mut expanded = 0;
        for id in branches {
            expanded += usize::from(self.expand_branch(&id, cx));
        }
        if expanded > 0 {
            self.rebuild_visible(None, Reveal::Keep, cx);
        }
        tracing::debug!(expanded, "tree branches expanded");
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        if !self.expanded.is_empty() {
            let hidden_rows = self.visible.len() - self.roots.len();
            let _span = tracing::info_span!("tree-collapse-all", hidden_rows).entered();
            self.cancel_all_loads();
            let root = self.selection.active.as_ref().map(|active| {
                let mut id = active.owner();
                while let Some(parent) = &self.locations[id].parent {
                    id = parent;
                }
                id.clone()
            });
            for id in self.expanded.drain() {
                cx.emit(TreeViewEvent::ExpandedChanged {
                    id,
                    expanded: false,
                });
            }
            self.rebuild_visible(root.as_ref(), Reveal::Nearest, cx);
            tracing::debug!("tree branches collapsed");
        }
    }

    pub fn visible_count(&self) -> usize {
        self.visible.len()
    }

    pub fn visible_id_at(&self, index: usize) -> Option<&Id> {
        self.visible.get(index).and_then(VisibleRow::node_id)
    }

    pub fn built_range(&self) -> Range<usize> {
        self.built.borrow().clone()
    }

    pub fn scroll_to_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.visible.len() {
            return;
        }
        let already_pending = self.scroll.0.borrow().deferred_scroll_to_item.is_some();
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        if !already_pending {
            // A draw already scheduled by the caller can consume the reveal.
            // Otherwise request a draw after this update, coalescing jumps.
            cx.spawn(async |this, cx| {
                let _ = this.update(cx, |tree, cx| {
                    if tree.scroll.0.borrow().deferred_scroll_to_item.is_some() {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }

    pub fn set_empty_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.empty_text = Some(text.into());
        cx.notify();
    }

    pub fn set_show_indent_guides(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_indent_guides = show;
        cx.notify();
    }

    fn retain_expanded_branches(&mut self) {
        self.expanded.retain(|id| {
            self.locations
                .get(id)
                .is_some_and(|location| location.is_branch)
        });
    }

    // Paths run from the node to its root. The index stores just one location
    // per node, including for deep trees.
    fn node_path<'a>(&'a self, mut id: &'a Id) -> Vec<usize> {
        let mut path = Vec::new();
        loop {
            let location = &self.locations[id];
            path.push(location.sibling_index);
            match &location.parent {
                Some(parent) => id = parent,
                None => return path,
            }
        }
    }

    fn node_at_path(&self, path: &[usize]) -> &TreeNode<Id, Data> {
        let (siblings, index) = self.siblings_at_path(path);
        &siblings[index]
    }

    fn siblings_at_path(&self, path: &[usize]) -> (&[TreeNode<Id, Data>], usize) {
        let (&target, ancestors) = path.split_first().expect("nonempty node path");
        let mut siblings = self.roots.as_slice();
        for &index in ancestors.iter().rev() {
            siblings = siblings[index].children.nodes();
        }
        (siblings, target)
    }

    fn rebuild_visible(&mut self, fallback: Option<&Id>, reveal: Reveal, cx: &mut Context<Self>) {
        let anchor = UniformAnchor::capture(&self.scroll, |index| {
            self.visible
                .get(index)
                .map(|row| (row.id.clone(), row.kind))
        });
        let previous_active_index = self.active_index();
        self.visible.clear();
        self.visible_indices.clear();
        let mut pending = vec![(self.roots.iter(), 0)];
        let mut start_loads = Vec::new();
        while let Some((siblings, depth)) = pending.last_mut() {
            let Some(node) = siblings.next() else {
                pending.pop();
                continue;
            };
            let depth = *depth;
            self.visible_indices
                .insert(node.id.clone(), self.visible.len());
            self.visible.push(VisibleRow {
                id: node.id.clone(),
                depth,
                kind: RowKind::Node,
            });
            if self.expanded.contains(&node.id) {
                let placeholder = match self.loads.get(&node.id) {
                    Some(LoadState::Queued { .. } | LoadState::Loading { .. }) => {
                        Some(RowKind::Loading)
                    }
                    Some(LoadState::Failed(_)) => Some(RowKind::Error),
                    state
                        if self.loader.is_some()
                            && (matches!(state, Some(LoadState::Reload))
                                || matches!(node.children, TreeChildren::Lazy)) =>
                    {
                        start_loads.push(node.id.clone());
                        Some(RowKind::Loading)
                    }
                    _ => None,
                };
                if let Some(kind) = placeholder {
                    self.visible.push(VisibleRow {
                        id: node.id.clone(),
                        depth: depth + 1,
                        kind,
                    });
                }
                pending.push((node.children.nodes().iter(), depth + 1));
            }
        }
        for id in start_loads {
            self.request_load(&id, cx);
        }
        anchor.restore(&self.scroll, self.visible.len(), |(id, kind)| {
            let index = *self.visible_indices.get(&id)? + usize::from(kind != RowKind::Node);
            self.visible
                .get(index)
                .filter(|row| row.kind == kind)
                .map(|_| index)
        });
        if self.visible.is_empty() {
            *self.built.borrow_mut() = 0..0;
        }
        self.reconcile_selection(fallback, previous_active_index, reveal, cx);
        cx.notify();
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        max_indent_depth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        tracing::trace!(first = range.start, count = range.len(), "tree rows built");
        let height = Space::S24.px(window, cx);
        let inset = Space::S8.px(window, cx);
        let indent = Space::S16.px(window, cx);
        let gap = Space::S4.px(window, cx);
        let hover = color("ghost_element_hover", cx);
        let selected_bg = color("ghost_element_selected", cx);
        let active_bg = color("ghost_element_active", cx);
        let focus_border = crate::palette(cx).border_focused;
        let focused = self.focus.is_focused(window);
        let a11y_active = window.is_a11y_active();
        let active_index = self.active_index();
        range
            .map(|index| {
                let row = &self.visible[index];
                let active = active_index == Some(index);
                let selected = row.kind == RowKind::Node && self.selected_ids().contains(&row.id);
                let keyboard_active = active && focused && window.last_input_was_keyboard();
                let row_id = self.id.clone();
                let base = h_flex()
                    .id(self.row_element_id(row))
                    .debug_selector(move || format!("{row_id}/row/{index}"))
                    .relative()
                    .w_full()
                    .h(height)
                    .overflow_hidden()
                    .pl(inset + indent * row.depth.min(max_indent_depth))
                    .pr(inset)
                    .gap(gap)
                    .when_some(
                        selected_bg.filter(|_| selected && !keyboard_active),
                        |row, color| row.bg(color),
                    )
                    .when_some(
                        hover.filter(|_| {
                            row.kind != RowKind::Loading && !crate::forced_colors_active(cx)
                        }),
                        |row, color| row.hover(|style| style.bg(color)),
                    )
                    .when(crate::forced_colors_active(cx), |row| {
                        let fg = gpui::Hsla::from(crate::colors::overlay_palette(cx).unwrap()[5]);
                        row.bg(if selected || keyboard_active {
                            selected_bg.unwrap_or_default()
                        } else {
                            crate::palette(cx).background
                        })
                        .text_color(if selected || keyboard_active {
                            fg
                        } else {
                            crate::palette(cx).text
                        })
                        .when(selected, |row| {
                            row.bg(selected_bg.unwrap_or_default())
                                .border_l_2()
                                .border_color(fg)
                        })
                        .group("forced-tree")
                        .group_hover("forced-tree", |s| {
                            let text = if selected || keyboard_active {
                                fg
                            } else {
                                crate::palette(cx).text
                            };
                            let style = s
                                .bg(if selected || keyboard_active {
                                    selected_bg.unwrap_or_default()
                                } else {
                                    crate::palette(cx).background
                                })
                                .text_color(text)
                                .border_1()
                                .border_color(text);
                            if selected { style.border_l_2() } else { style }
                        })
                        .group_active("forced-tree", |s| {
                            let text = if selected {
                                fg
                            } else {
                                crate::palette(cx).text
                            };
                            let style = s
                                .bg(if selected {
                                    selected_bg.unwrap_or_default()
                                } else {
                                    crate::palette(cx).background
                                })
                                .text_color(text)
                                .border_1()
                                .border_b_2()
                                .border_color(text);
                            if selected { style.border_l_2() } else { style }
                        })
                        .when(keyboard_active, |row| {
                            row.child(crate::button::focus_ring(cx))
                        })
                    })
                    .when(keyboard_active && !crate::forced_colors_active(cx), |row| {
                        let background = selected_bg
                            .filter(|_| selected)
                            .or(active_bg)
                            .unwrap_or_default();
                        row.child(
                            // Paint the fill and focus border together as a single row quad.
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    window.paint_quad(quad(
                                        bounds,
                                        gpui::Corners::default(),
                                        background,
                                        // ui-rules: retain the tree's standard one-pixel focus border.
                                        Edges::all(px(1.)),
                                        focus_border,
                                        Default::default(),
                                    ));
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    });
                let slot = h_flex().w(indent).h_full().flex_none().justify_center();
                let label_id = self.id.clone();
                let node = self.row_node(row);
                let base = base.when(a11y_active, |base| {
                    self.attach_a11y_row(base, row, node, active, cx)
                });
                match row.kind {
                    RowKind::Node => {
                        let expanded = self.is_expanded(&row.id);
                        let (node, _, _) = node.expect("node row has content");
                        let row_context = TreeRowContext {
                            depth: row.depth,
                            is_expanded: expanded,
                            is_loading: matches!(
                                self.loads.get(&row.id),
                                Some(LoadState::Queued { .. } | LoadState::Loading { .. })
                            ),
                            is_selected: selected,
                            is_active: active,
                            is_focused: active && focused,
                        };
                        let content = match &self.renderer {
                            Some(renderer) => renderer(node, row_context, window, cx),
                            None => Label::new(node.label.clone()).truncate().into_any_element(),
                        };
                        let disclosure = if self.locations[&row.id].is_branch {
                            let node_id = row.id.clone();
                            let id = self.id.clone();
                            slot.id("disclosure")
                                .debug_selector(move || format!("{id}/disclosure/{index}"))
                                .cursor_pointer()
                                .on_click(cx.listener(move |tree, _, _, cx| {
                                    cx.stop_propagation();
                                    tree.toggle_expanded(&node_id, cx);
                                }))
                                .child(
                                    Icon::new(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(IconSize::Small)
                                    .color(TextColor::Muted),
                                )
                                .into_any_element()
                        } else {
                            slot.into_any_element()
                        };
                        let id = row.id.clone();
                        base.on_click(cx.listener(move |tree, event, window, cx| {
                            tree.click_node(&id, event, window, cx);
                        }))
                        .child(disclosure)
                        .child(
                            div()
                                .debug_selector(move || format!("{label_id}/label/{index}"))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(content),
                        )
                        .into_any_element()
                    }
                    RowKind::Loading => base
                        .child(slot)
                        .child(
                            Label::new(yard_i18n::t(cx, "yard_ui.tree_loading"))
                                .color(TextColor::Muted)
                                .truncate(),
                        )
                        .into_any_element(),
                    RowKind::Error => {
                        let Some(LoadState::Failed(message)) = self.loads.get(&row.id) else {
                            unreachable!("an error row has a failed load");
                        };
                        let id = row.id.clone();
                        base.child(
                            h_flex()
                                .id("retry")
                                .debug_selector(move || format!("{label_id}/error/{index}"))
                                .w_full()
                                .h_full()
                                .min_w_0()
                                .gap(gap)
                                .cursor_pointer()
                                .on_click(cx.listener(move |tree, _, window, cx| {
                                    cx.stop_propagation();
                                    tree.focus.focus(window, cx);
                                    tree.reload_children(&id, cx);
                                }))
                                .child(
                                    slot.child(
                                        Icon::new(IconName::XCircle)
                                            .size(IconSize::Small)
                                            .color(TextColor::Error),
                                    ),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Label::new(message.clone())
                                            .color(TextColor::Error)
                                            .truncate(),
                                    ),
                                )
                                .child(
                                    Label::new(yard_i18n::t(cx, "yard_ui.tree_retry"))
                                        .color(TextColor::Accent),
                                ),
                        )
                        .into_any_element()
                    }
                }
            })
            .collect()
    }

    fn active_guide_branch(&self) -> Option<&Id> {
        let active = self.selection.active.as_ref()?;
        let id = active.owner();
        if matches!(active, ActiveRow::Retry(_)) || self.is_expanded(id) {
            Some(id)
        } else {
            self.locations[id].parent.as_ref()
        }
    }

    fn is_descendant(&self, id: &Id, ancestor: &Id) -> bool {
        let mut parent = self.locations[id].parent.as_ref();
        while let Some(id) = parent {
            if id == ancestor {
                return true;
            }
            parent = self.locations[id].parent.as_ref();
        }
        false
    }
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> Render for TreeView<Id, Data> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.focused = self.focus.is_focused(window);
        self.flush_completed_loads(cx);
        let root = div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden();
        let root = self.interactive_root(root, window, cx);
        let root = self.attach_a11y_root(root, cx);
        if self.visible.is_empty() {
            let text = self
                .empty_text
                .clone()
                .unwrap_or_else(|| yard_i18n::t(cx, "yard_ui.no_items"));
            return root.child(
                div()
                    .p(Space::S8.px(window, cx))
                    .child(Label::new(text).color(TextColor::Muted).truncate()),
            );
        }

        let inset = Space::S8.px(window, cx);
        let indent = Space::S16.px(window, cx);
        let label_width = Space::S48.px(window, cx);
        let reserved_width = inset * 2. + indent + Space::S4.px(window, cx) + label_width;
        let max_indent_depth = Rc::new(Cell::new(0));
        let row_indent_depth = max_indent_depth.clone();
        let tree = cx.weak_entity();
        let mut list = uniform_list("rows", self.visible.len(), move |range, window, cx| {
            tree.update(cx, |tree, cx| {
                tree.render_rows(range, row_indent_depth.get(), window, cx)
            })
            .unwrap_or_default()
        });
        // Keep the uniform list's tracked offset and let the shared wheel handler pick the axis.
        list.style().overflow.y = Some(Overflow::Hidden);
        let list = list
            .with_sizing_behavior(ListSizingBehavior::Auto)
            .track_scroll(&self.scroll)
            .size_full()
            .with_decoration(BuiltRange(self.built.clone()));
        let list = if self.show_indent_guides {
            let guide_indent_depth = max_indent_depth.clone();
            list.with_decoration(
                indent_guides(indent, IndentGuideColors::panel(cx))
                    .with_compute_indents_fn(cx.entity(), move |tree, range, _, _| {
                        let max_depth = guide_indent_depth.get();
                        tree.visible[range]
                            .iter()
                            .map(|row| row.depth.min(max_depth))
                            .collect()
                    })
                    .with_render_fn(cx.entity(), move |tree, params, _, _| {
                        let active = tree.active_guide_branch();
                        params
                            .indent_guides
                            .into_iter()
                            .map(|layout| {
                                let is_active = active.is_some_and(|branch| {
                                    let depth = tree.locations[branch].depth;
                                    if layout.offset.x != depth {
                                        return false;
                                    }
                                    let first_child = tree.visible_indices[branch] + 1;
                                    let row = layout.offset.y.max(first_child);
                                    row < layout.offset.y + layout.length && {
                                        let entry = &tree.visible[row];
                                        tree.is_descendant(&entry.id, branch)
                                            || (entry.kind != RowKind::Node && &entry.id == branch)
                                    }
                                });
                                let bounds = Bounds::new(
                                    point(
                                        layout.offset.x * params.indent_size + inset + indent / 2.,
                                        layout.offset.y * params.item_height,
                                    ),
                                    // ui-rules: match Zed's one-pixel indent guide stroke.
                                    size(px(1.), layout.length * params.item_height),
                                );
                                RenderedIndentGuide {
                                    bounds,
                                    layout,
                                    is_active,
                                    hitbox: None,
                                }
                            })
                            .collect()
                    }),
            )
        } else {
            list
        };
        root.on_scroll(cx.listener(|tree, event, window, cx| {
            let scroll = tree.scroll.0.borrow();
            if scroll_wheel_step(event, window, None, Some(&scroll.base_handle)).is_some() {
                cx.notify();
                cx.stop_propagation();
            }
        }))
        // Read the actual viewport width before the list builds its displayed rows.
        .child(
            canvas(
                move |bounds, _, _| {
                    let available = (bounds.size.width - reserved_width).max(Pixels::ZERO);
                    max_indent_depth.set((available.to_f64() / indent.to_f64()).floor() as usize);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(list)
        .custom_scrollbars(
            scrollbars(
                ScrollAxes::Vertical,
                (self.id.clone(), "vertical-scrollbar"),
                &self.scroll,
            ),
            window,
            cx,
        )
    }
}

// UniformList also calls the row builder to measure one item. Its decoration gets
// the actual built range for the frame, without the measurement call.
struct BuiltRange(Rc<RefCell<Range<usize>>>);

impl UniformListDecoration for BuiltRange {
    fn compute(
        &self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        *self.0.borrow_mut() = range;
        Empty.into_any_element()
    }
}

fn index_nodes<Id: Clone + Eq + Hash, Data>(
    roots: &[TreeNode<Id, Data>],
    parent: Option<&Id>,
    depth: usize,
    previous_locations: &HashMap<Id, NodeLocation<Id>>,
    next_element_key: &mut u64,
) -> Result<HashMap<Id, NodeLocation<Id>>, TreeViewError> {
    let mut locations = HashMap::new();
    let mut pending = vec![(roots.iter().enumerate(), parent, depth)];
    while let Some((siblings, parent, depth)) = pending.last_mut() {
        let Some((sibling_index, node)) = siblings.next() else {
            pending.pop();
            continue;
        };
        let depth = *depth;
        let previous = locations.insert(
            node.id.clone(),
            NodeLocation {
                element_key: if let Some(previous) = previous_locations.get(&node.id) {
                    previous.element_key
                } else {
                    let key = *next_element_key;
                    *next_element_key += 1;
                    key
                },
                parent: parent.cloned(),
                sibling_index,
                depth,
                is_branch: !matches!(node.children, TreeChildren::Leaf),
                is_lazy: matches!(node.children, TreeChildren::Lazy),
                search_label: node.label.to_lowercase(),
            },
        );
        if previous.is_some() {
            return Err(TreeViewError::DuplicateNodeId);
        }
        if let TreeChildren::Loaded(children) = &node.children {
            pending.push((children.iter().enumerate(), Some(&node.id), depth + 1));
        }
    }
    Ok(locations)
}

fn descendants<Id, Data>(
    roots: &[TreeNode<Id, Data>],
) -> impl Iterator<Item = &TreeNode<Id, Data>> {
    let mut pending = vec![roots.iter()];
    std::iter::from_fn(move || {
        while let Some(siblings) = pending.last_mut() {
            if let Some(node) = siblings.next() {
                if let TreeChildren::Loaded(children) = &node.children {
                    pending.push(children.iter());
                }
                return Some(node);
            }
            pending.pop();
        }
        None
    })
}

fn duplicate_refused(error: TreeViewError) -> TreeViewError {
    tracing::warn!(reason = %error, "refused tree update");
    log::warn!("refused tree update: {error}");
    error
}
