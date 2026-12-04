//! Wraps Zed's indent guide decoration from `ui` (GPL-3.0-or-later).

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    hash::Hash,
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, Context, ElementId, Empty, InteractiveElement, IntoElement,
    ListSizingBehavior, Overflow, ParentElement, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, UniformListDecoration,
    UniformListScrollHandle, Window, canvas, div, uniform_list,
};
use ui::{FluentBuilder, IndentGuideColors, WithScrollbar, indent_guides};

use crate::{
    Icon, IconName, IconSize, Label, ScrollAxes, Space, TextColor, color, h_flex,
    scroll::{scroll_wheel_step, scrollbars},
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
}

impl<Id, Data> TreeChildren<Id, Data> {
    fn nodes(&self) -> &[TreeNode<Id, Data>] {
        match self {
            Self::Leaf => &[],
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
}

struct NodeLocation<Id> {
    parent: Option<Id>,
    sibling_index: usize,
    depth: usize,
    is_branch: bool,
}

struct VisibleRow<Id> {
    id: Id,
    depth: usize,
}

type NodeRenderer<Id, Data> =
    dyn Fn(&TreeNode<Id, Data>, TreeRowContext, &mut Window, &mut App) -> AnyElement;

/// A virtualized tree with fixed-height rows and expansion tracked by node ID.
pub struct TreeView<Id, Data = ()> {
    id: ElementId,
    roots: Vec<TreeNode<Id, Data>>,
    locations: HashMap<Id, NodeLocation<Id>>,
    expanded: HashSet<Id>,
    visible: Vec<VisibleRow<Id>>,
    visible_indices: HashMap<Id, usize>,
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
            roots: Vec::new(),
            locations: HashMap::new(),
            expanded: HashSet::new(),
            visible: Vec::new(),
            visible_indices: HashMap::new(),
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
        let locations = index_nodes(&roots, None, 0).map_err(duplicate_refused)?;
        self.roots = roots;
        self.locations = locations;
        self.retain_expanded_branches();
        self.rebuild_visible(cx);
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
        let incoming =
            index_nodes(&children, Some(parent), location.depth + 1).map_err(duplicate_refused)?;
        let path = self.node_path(parent);
        let old_ids: HashSet<_> = descendants(self.node_at_path(&path).children.nodes())
            .map(|node| node.id.clone())
            .collect();
        if incoming
            .keys()
            .any(|id| self.locations.contains_key(id) && !old_ids.contains(id))
        {
            return Err(duplicate_refused(TreeViewError::DuplicateNodeId));
        }

        let mut siblings = &mut self.roots;
        let (&target, ancestors) = path.split_first().expect("nonempty node path");
        for &index in ancestors.iter().rev() {
            match &mut siblings[index].children {
                TreeChildren::Loaded(children) => siblings = children,
                TreeChildren::Leaf => unreachable!("an ancestor has children"),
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
        self.locations.extend(incoming);
        if self.visible_indices.contains_key(parent) {
            self.rebuild_visible(cx);
        }
        tracing::debug!("tree children set");
        Ok(())
    }

    pub fn is_expanded(&self, id: &Id) -> bool {
        self.expanded.contains(id)
    }

    pub fn expand(&mut self, id: &Id, cx: &mut Context<Self>) {
        let Some(location) = self.locations.get(id) else {
            return;
        };
        if !location.is_branch || self.is_expanded(id) {
            return;
        }
        let _span =
            tracing::info_span!("tree-expand", depth = location.depth, lazy = false).entered();
        self.expanded.insert(id.clone());
        if self.visible_indices.contains_key(id) {
            self.rebuild_visible(cx);
        }
        tracing::debug!("tree node expanded");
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
        if visible_index.is_some() {
            self.rebuild_visible(cx);
        }
        tracing::debug!("tree node collapsed");
    }

    pub fn toggle_expanded(&mut self, id: &Id, cx: &mut Context<Self>) {
        if self.is_expanded(id) {
            self.collapse(id, cx);
        } else {
            self.expand(id, cx);
        }
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        if !self.expanded.is_empty() {
            let hidden_rows = self.visible.len() - self.roots.len();
            let _span = tracing::info_span!("tree-collapse-all", hidden_rows).entered();
            self.expanded.clear();
            self.rebuild_visible(cx);
            tracing::debug!("tree branches collapsed");
        }
    }

    pub fn visible_count(&self) -> usize {
        self.visible.len()
    }

    pub fn visible_id_at(&self, index: usize) -> Option<&Id> {
        self.visible.get(index).map(|row| &row.id)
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
        let (&target, ancestors) = path.split_first().expect("nonempty node path");
        let mut siblings = self.roots.as_slice();
        for &index in ancestors.iter().rev() {
            siblings = siblings[index].children.nodes();
        }
        &siblings[target]
    }

    fn rebuild_visible(&mut self, cx: &mut Context<Self>) {
        self.visible.clear();
        self.visible_indices.clear();
        let mut pending = vec![(self.roots.iter(), 0)];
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
            });
            if self.expanded.contains(&node.id) {
                pending.push((node.children.nodes().iter(), depth + 1));
            }
        }
        {
            let mut scroll = self.scroll.0.borrow_mut();
            if self.visible.is_empty() {
                scroll.base_handle.set_offset(Point::default());
                scroll.deferred_scroll_to_item = None;
                *self.built.borrow_mut() = 0..0;
            } else if let Some(request) = &mut scroll.deferred_scroll_to_item {
                request.item_index = request.item_index.min(self.visible.len() - 1);
            }
        }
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
        range
            .map(|index| {
                let row = &self.visible[index];
                let expanded = self.is_expanded(&row.id);
                let node = self.node_at_path(&self.node_path(&row.id));
                let row_context = TreeRowContext {
                    depth: row.depth,
                    is_expanded: expanded,
                };
                let content = match &self.renderer {
                    Some(renderer) => renderer(node, row_context, window, cx),
                    None => Label::new(node.label.clone()).truncate().into_any_element(),
                };
                let slot = h_flex().w(indent).h_full().flex_none().justify_center();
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
                let row_id = self.id.clone();
                let label_id = self.id.clone();
                h_flex()
                    .id(index)
                    .debug_selector(move || format!("{row_id}/row/{index}"))
                    .w_full()
                    .h(height)
                    .overflow_hidden()
                    .pl(inset + indent * row.depth.min(max_indent_depth))
                    .pr(inset)
                    .gap(gap)
                    .when_some(hover, |row, color| row.hover(|style| style.bg(color)))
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
            })
            .collect()
    }
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> Render for TreeView<Id, Data> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden();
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
                    .with_left_offset(inset + indent / 2.)
                    .with_compute_indents_fn(cx.entity(), move |tree, range, _, _| {
                        let max_depth = guide_indent_depth.get();
                        tree.visible[range]
                            .iter()
                            .map(|row| row.depth.min(max_depth))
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
                parent: parent.cloned(),
                sibling_index,
                depth,
                is_branch: matches!(node.children, TreeChildren::Loaded(_)),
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
