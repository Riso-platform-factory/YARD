#[cfg(any(debug_assertions, feature = "test-support"))]
use gpui::accesskit::Node;
use gpui::{App, Div, Role, SharedString, Stateful, StatefulInteractiveElement};

pub(super) struct RowAccessibility {
    #[cfg(any(debug_assertions, feature = "test-support"))]
    id: gpui::ElementId,
    pub index: usize,
    label: SharedString,
    description: Option<SharedString>,
}

impl RowAccessibility {
    pub fn new(
        _id: gpui::ElementId,
        index: usize,
        count: usize,
        label: Option<SharedString>,
        active: bool,
        cx: &App,
    ) -> Self {
        let position = (active || label.is_none()).then(|| {
            yard_i18n::t_with(
                cx,
                "yard_ui.list_item_position",
                &[
                    ("position", &(index + 1).to_string()),
                    ("total", &count.to_string()),
                ],
            )
        });
        Self {
            #[cfg(any(debug_assertions, feature = "test-support"))]
            id: _id,
            index,
            label: label.unwrap_or_else(|| position.clone().unwrap()),
            description: if active { position } else { None },
        }
    }

    pub fn is_active(&self) -> bool {
        self.description.is_some()
    }

    pub fn attach(&self, row: Stateful<Div>, control_focused: bool) -> Stateful<Div> {
        let row = row
            .role(Role::ListItem)
            .aria_label(self.label.clone())
            .aria_position_in_set(self.index + 1);
        if let Some(description) = &self.description {
            let row = row.aria_description(description.clone());
            if control_focused {
                row
            } else {
                row.aria_active_descendant()
            }
        } else {
            row
        }
    }

    #[cfg(any(debug_assertions, feature = "test-support"))]
    fn node(&self) -> Node {
        let mut node = Node::new(Role::ListItem);
        node.set_label(self.label.as_str());
        node.set_position_in_set(self.index);
        if let Some(description) = &self.description {
            node.set_description(description.as_str());
        }
        node
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[cfg(any(debug_assertions, feature = "test-support"))]
impl super::VirtualList {
    #[doc(hidden)]
    pub fn debug_a11y_snapshot(
        &self,
        window: &gpui::Window,
        _: &App,
    ) -> gpui::accesskit::TreeUpdate {
        // TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
        #[allow(deprecated)]
        use gpui::accesskit::{NodeId, Tree, TreeId, TreeUpdate};
        use std::hash::{DefaultHasher, Hash, Hasher};

        let row_id = |row: &RowAccessibility| {
            let mut hash = DefaultHasher::new();
            row.id.hash(&mut hash);
            NodeId(hash.finish().max(1))
        };
        let drawn = self.drawn.borrow();
        let root_id = NodeId(0);
        let mut root = Node::new(Role::List);
        root.set_label(self.name.as_str());
        root.set_size_of_set(self.count());
        root.set_children(drawn.rows.iter().map(row_id).collect::<Vec<_>>());
        let active = drawn.rows.iter().find(|row| row.is_active()).map(row_id);
        let controls = self.controls.borrow();
        let focused_control = controls
            .rows
            .values()
            .flatten()
            .find(|member| {
                member
                    .focus
                    .upgrade()
                    .is_some_and(|focus| focus.is_focused(window))
            })
            .map(|member| super::controls::node_id(&member.id));
        if let Some(active) = active.filter(|_| focused_control.is_none()) {
            root.set_active_descendant(active);
        }
        let mut nodes: Vec<_> = drawn
            .rows
            .iter()
            .map(|row| (row_id(row), row.node()))
            .collect();
        for row in &drawn.rows {
            let mut children = Vec::new();
            let mut groups = std::collections::HashMap::new();
            for member in controls.rows.get(&row.index).into_iter().flatten() {
                let id = super::controls::node_id(&member.id);
                nodes.push((id, member.node.clone()));
                if let Some((group_id, group_node)) = &member.group {
                    let group_id = super::controls::node_id(group_id);
                    let position = *groups.entry(group_id).or_insert_with(|| {
                        children.push(group_id);
                        nodes.push((group_id, group_node.as_ref().clone()));
                        nodes.len() - 1
                    });
                    nodes[position].1.push_child(id);
                } else {
                    children.push(id);
                }
            }
            if let Some((_, node)) = nodes.iter_mut().find(|(id, _)| *id == row_id(row)) {
                node.set_children(children);
            }
        }
        nodes.push((root_id, root));
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: if let Some(control) = focused_control {
                control
            } else if self.focus.is_focused(window) {
                active.unwrap_or(root_id)
            } else {
                root_id
            },
        }
    }
}
