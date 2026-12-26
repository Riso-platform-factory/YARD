use super::{LoadState, RowKind, TreeNode, TreeSelectionMode, TreeView, VisibleRow};
use gpui::{
    App, Context, Div, Stateful, StatefulInteractiveElement, Window,
    accesskit::{Action, Node, Role},
};
use std::hash::Hash;

struct RowAccessibility {
    label: gpui::SharedString,
    depth: usize,
    position: usize,
    sibling_count: usize,
    expanded: Option<bool>,
    selected: Option<bool>,
    description: Option<String>,
    action: Option<Action>,
}

impl RowAccessibility {
    fn write(self, node: &mut Node) {
        node.set_label(self.label.as_str());
        node.set_level(self.depth);
        node.set_position_in_set(self.position);
        node.set_size_of_set(self.sibling_count);
        if let Some(expanded) = self.expanded {
            node.set_expanded(expanded);
        }
        if let Some(selected) = self.selected {
            node.set_selected(selected);
        }
        if let Some(description) = self.description {
            node.set_description(description);
        }
        if let Some(action) = self.action {
            node.add_action(action);
        }
    }
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    /// Names the tree for assistive technology.
    pub fn with_aria_label(mut self, label: impl Into<gpui::SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    fn a11y_label(&self, cx: &App) -> gpui::SharedString {
        self.aria_label
            .clone()
            .unwrap_or_else(|| yard_i18n::t(cx, "yard_ui.tree_view"))
    }

    pub(super) fn row_element_id(&self, row: &VisibleRow<Id>) -> u64 {
        let kind = match row.kind {
            RowKind::Node => 0,
            RowKind::Loading => 1,
            RowKind::Error => 2,
        };
        self.locations[&row.id].element_key * 3 + kind
    }

    pub(super) fn attach_a11y_root(&self, element: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let built = self.built.clone();
        let active = self.active_index();
        let multiple = self.selection_mode() == TreeSelectionMode::Multiple;
        element
            .role(Role::Tree)
            .aria_label(self.a11y_label(cx))
            .a11y_synthetic_children(move |builder| {
                let root = builder.parent_node();
                if multiple {
                    root.set_multiselectable();
                }
                // The list prepaints its rows in order before any scroll decorations.
                let built = built.borrow();
                if let Some(index) = active.filter(|index| built.contains(index))
                    && let Some(&child) = root.children().get(index - built.start)
                {
                    root.set_active_descendant(child);
                }
            })
    }

    pub(super) fn row_node(
        &self,
        row: &VisibleRow<Id>,
    ) -> Option<(&TreeNode<Id, Data>, usize, usize)> {
        row.node_id().map(|id| {
            let path = self.node_path(id);
            let (siblings, position) = self.siblings_at_path(&path);
            (&siblings[position], position, siblings.len())
        })
    }

    pub(super) fn attach_a11y_row(
        &self,
        element: Stateful<Div>,
        row: &VisibleRow<Id>,
        node: Option<(&TreeNode<Id, Data>, usize, usize)>,
        active: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let semantics = self.a11y_row(row, node, active, cx);
        let action = semantics.action;
        let mut element = element
            .role(Role::TreeItem)
            .a11y_synthetic_children(move |builder| semantics.write(builder.parent_node()));
        if let Some(action) = action {
            let id = row.id.clone();
            let listener = cx.listener(move |tree, _: &(), window, cx| {
                tree.dispatch_a11y_row_action(&id, action, window, cx);
            });
            element = element.on_a11y_action(action, move |_, window, cx| {
                listener(&(), window, cx);
            });
        }
        element
    }

    fn a11y_row(
        &self,
        row: &VisibleRow<Id>,
        node: Option<(&TreeNode<Id, Data>, usize, usize)>,
        active: bool,
        cx: &App,
    ) -> RowAccessibility {
        let expanded = (row.kind == RowKind::Node && self.locations[&row.id].is_branch)
            .then(|| self.is_expanded(&row.id));
        let selected = (row.kind == RowKind::Node
            && self.selection_mode() != TreeSelectionMode::None)
            .then(|| self.selected_ids().contains(&row.id));
        let (label, position, sibling_count) = match row.kind {
            RowKind::Node => {
                let (node, position, count) = node.expect("node row has content");
                // A refresh placeholder occupies the first position before retained children.
                let offset = self.locations[&row.id]
                    .parent
                    .as_ref()
                    .and_then(|parent| self.visible.get(self.visible_indices[parent] + 1))
                    .map_or(0, |first_child| {
                        usize::from(first_child.kind != RowKind::Node)
                    });
                (node.label.clone(), position + offset, count + offset)
            }
            RowKind::Loading => (
                yard_i18n::t(cx, "yard_ui.tree_loading"),
                0,
                self.refresh_sibling_count(&row.id),
            ),
            RowKind::Error => {
                let Some(LoadState::Failed(message)) = self.loads.get(&row.id) else {
                    unreachable!("an error row has a failed load");
                };
                let retry = yard_i18n::t(cx, "yard_ui.tree_retry");
                (
                    format!("{message}. {retry}").into(),
                    0,
                    self.refresh_sibling_count(&row.id),
                )
            }
        };
        let description = active.then(|| {
            let mut description = yard_i18n::t_with(
                cx,
                "yard_ui.tree_item_level",
                &[("level", &(row.depth + 1).to_string())],
            )
            .to_string();
            let state = match (row.kind, expanded, self.loads.get(&row.id)) {
                (_, Some(false), _) => Some("yard_ui.tree_item_closed"),
                (_, Some(true), Some(LoadState::Queued { .. } | LoadState::Loading { .. })) => {
                    Some("yard_ui.tree_item_loading")
                }
                (RowKind::Error, _, _) | (_, Some(true), Some(LoadState::Failed(_))) => {
                    Some("yard_ui.tree_item_failed")
                }
                (_, Some(true), _) => Some("yard_ui.tree_item_open"),
                _ => None,
            };
            if let Some(state) = state {
                description.push_str(", ");
                description.push_str(&yard_i18n::t(cx, state));
            }
            description.push_str(", ");
            description.push_str(&yard_i18n::t_with(
                cx,
                "yard_ui.tree_item_position",
                &[
                    ("position", &(position + 1).to_string()),
                    ("total", &sibling_count.to_string()),
                ],
            ));
            if let Some(selected) = selected {
                description.push_str(", ");
                description.push_str(&yard_i18n::t(
                    cx,
                    if selected {
                        "yard_ui.tree_item_selected"
                    } else {
                        "yard_ui.tree_item_unselected"
                    },
                ));
            }
            description
        });
        let action = match (row.kind, expanded) {
            (_, Some(false)) => Some(Action::Expand),
            (_, Some(true)) => Some(Action::Collapse),
            (RowKind::Error, _) => Some(Action::Click),
            _ => None,
        };
        RowAccessibility {
            label,
            depth: row.depth,
            position,
            sibling_count,
            expanded,
            selected,
            description,
            action,
        }
    }

    fn refresh_sibling_count(&self, parent: &Id) -> usize {
        let branch = self.node_at_path(&self.node_path(parent));
        1 + branch.children.nodes().len()
    }

    fn dispatch_a11y_row_action(
        &mut self,
        id: &Id,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible_indices.contains_key(id) {
            return;
        }
        match action {
            Action::Expand => self.expand(id, cx),
            Action::Collapse => self.collapse(id, cx),
            Action::Click
                if self.is_expanded(id)
                    && matches!(self.loads.get(id), Some(LoadState::Failed(_))) =>
            {
                self.focus.focus(window, cx);
                self.reload_children(id, cx);
            }
            _ => {}
        }
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[cfg(any(debug_assertions, feature = "test-support"))]
impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    fn built_a11y_indices(&self) -> std::ops::Range<usize> {
        let built = self.built_range();
        built.start..built.end.min(self.visible_count())
    }

    #[doc(hidden)]
    pub fn debug_a11y_snapshot(&self, _: &Window, cx: &App) -> gpui::accesskit::TreeUpdate {
        // TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
        #[allow(deprecated)]
        use gpui::accesskit::{NodeId, Tree, TreeId, TreeUpdate};

        let root_id = NodeId(0);
        let mut root = Node::new(Role::Tree);
        root.set_label(self.a11y_label(cx).as_str());
        if self.selection_mode() == TreeSelectionMode::Multiple {
            root.set_multiselectable();
        }
        let active_index = self.active_index();
        let mut nodes = Vec::new();
        for index in self.built_a11y_indices() {
            let row = &self.visible[index];
            let id = NodeId(self.row_element_id(row));
            let active = active_index == Some(index);
            let mut node = Node::new(Role::TreeItem);
            self.a11y_row(row, self.row_node(row), active, cx)
                .write(&mut node);
            if active {
                root.set_active_descendant(id);
            }
            root.push_child(id);
            nodes.push((id, node));
        }
        nodes.push((root_id, root));
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: root_id,
        }
    }

    #[doc(hidden)]
    pub fn debug_dispatch_a11y_action(
        &mut self,
        request: gpui::accesskit::ActionRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui::accesskit::TreeId;

        if request.target_tree != TreeId::ROOT {
            return;
        }
        for index in self.built_a11y_indices() {
            let row = &self.visible[index];
            if self.row_element_id(row) == request.target_node.0 {
                if self.a11y_row(row, self.row_node(row), false, cx).action == Some(request.action)
                {
                    let id = row.id.clone();
                    self.dispatch_a11y_row_action(&id, request.action, window, cx);
                }
                return;
            }
        }
    }
}
