use super::{
    LoadState, TreeChildren, TreeNode, TreeView, TreeViewError, descendants, duplicate_refused,
    index_nodes,
};
use crate::Reveal;
use gpui::{Context, SharedString};
use std::{hash::Hash, mem, slice};

/// A change to a tree. A missing parent means the root level.
pub enum TreeEdit<Id, Data = ()> {
    /// An index past the end appends the node.
    Insert {
        parent: Option<Id>,
        index: usize,
        node: TreeNode<Id, Data>,
    },
    /// Removes the node and all its descendants.
    Remove {
        id: Id,
    },
    Rename {
        id: Id,
        label: SharedString,
    },
    /// The index counts siblings after taking the node out.
    Move {
        id: Id,
        parent: Option<Id>,
        index: usize,
    },
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    /// Applies edits in order, stopping at the first refusal. Earlier edits stay applied.
    pub fn edit(
        &mut self,
        edits: impl IntoIterator<Item = TreeEdit<Id, Data>>,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeViewError> {
        let span = tracing::info_span!("tree-edit", edits = tracing::field::Empty).entered();
        let mut applied = 0usize;
        let mut rebuild = false;
        let result = edits.into_iter().try_for_each(|edit| {
            rebuild |= self.apply_edit(edit)?;
            applied += 1;
            Ok(())
        });
        span.record("edits", applied + usize::from(result.is_err()));
        if rebuild {
            self.rebuild_visible(None, Reveal::Keep, cx);
        } else if applied > 0 {
            cx.notify();
        }
        self.pump_loads(cx);
        match result {
            Ok(()) => tracing::debug!("tree edits applied"),
            Err(error @ TreeViewError::DuplicateNodeId) => return Err(duplicate_refused(error)),
            Err(error) => tracing::debug!(reason = %error, "refused tree edit"),
        }
        result
    }

    // Until the first visible change, the old row index still answers visibility queries.
    fn apply_edit(&mut self, edit: TreeEdit<Id, Data>) -> Result<bool, TreeViewError> {
        match edit {
            TreeEdit::Insert {
                parent,
                index,
                node,
            } => {
                let depth = self.destination(parent.as_ref(), None)?;
                let mut next = self.next_element_key;
                let incoming = index_nodes(
                    slice::from_ref(&node),
                    parent.as_ref(),
                    depth,
                    &self.locations,
                    &mut next,
                )?;
                if incoming.keys().any(|id| self.locations.contains_key(id)) {
                    return Err(TreeViewError::DuplicateNodeId);
                }
                self.next_element_key = next;
                self.locations.extend(incoming);
                Ok(self.attach(parent.as_ref(), index, node))
            }
            TreeEdit::Remove { id } => {
                let node = self.detach(&id)?;
                self.forget_nodes(descendants(slice::from_ref(&node)).map(|node| &node.id));
                Ok(self.visible_indices.contains_key(&id))
            }
            TreeEdit::Rename { id, label } => {
                let location = self
                    .locations
                    .get_mut(&id)
                    .ok_or(TreeViewError::UnknownNode)?;
                location.search_label = label.to_lowercase();
                self.node_mut(&id).label = label;
                Ok(false)
            }
            TreeEdit::Move { id, parent, index } => {
                if !self.locations.contains_key(&id) {
                    return Err(TreeViewError::UnknownNode);
                }
                let depth = self.destination(parent.as_ref(), Some(&id))?;
                let node = self.detach(&id)?;
                let location = self.locations.get_mut(&id).expect("detached node");
                location.parent = parent.clone();
                let old_depth = mem::replace(&mut location.depth, depth);
                self.shift_depths(node.children.nodes(), old_depth, depth);
                let visible = self.attach(parent.as_ref(), index, node);
                Ok(visible || self.visible_indices.contains_key(&id))
            }
        }
    }

    fn destination(
        &self,
        parent: Option<&Id>,
        moving: Option<&Id>,
    ) -> Result<usize, TreeViewError> {
        let Some(parent) = parent else { return Ok(0) };
        let location = self
            .locations
            .get(parent)
            .ok_or(TreeViewError::UnknownParent)?;
        if moving.is_some_and(|id| id == parent || self.is_descendant(parent, id)) {
            return Err(TreeViewError::MoveIntoItself);
        }
        if location.is_lazy
            && matches!(
                self.node_at_path(&self.node_path(parent)).children,
                TreeChildren::Lazy
            )
        {
            return Err(TreeViewError::NotLoaded);
        }
        Ok(location.depth + 1)
    }

    fn detach(&mut self, id: &Id) -> Result<TreeNode<Id, Data>, TreeViewError> {
        let location = self.locations.get(id).ok_or(TreeViewError::UnknownNode)?;
        let index = location.sibling_index;
        let parent = location.parent.clone();
        Ok(self.update_siblings(parent.as_ref(), index, Vec::remove))
    }

    fn attach(&mut self, parent: Option<&Id>, index: usize, node: TreeNode<Id, Data>) -> bool {
        if let Some(id) = parent {
            self.locations
                .get_mut(id)
                .expect("indexed parent")
                .is_branch = true;
        }
        self.update_siblings(parent, index, |siblings, index| {
            siblings.insert(index, node)
        });
        parent.is_none_or(|id| self.visible_indices.contains_key(id) && self.is_expanded(id))
    }

    fn update_siblings<T>(
        &mut self,
        parent: Option<&Id>,
        index: usize,
        change: impl FnOnce(&mut Vec<TreeNode<Id, Data>>, usize) -> T,
    ) -> T {
        let path = self.parent_path(parent);
        let siblings = children_mut(&mut self.roots, &path);
        let start = index.min(siblings.len());
        let result = change(siblings, start);
        for (index, node) in siblings.iter().enumerate().skip(start) {
            self.locations
                .get_mut(&node.id)
                .expect("indexed sibling")
                .sibling_index = index;
        }
        result
    }

    fn node_mut(&mut self, id: &Id) -> &mut TreeNode<Id, Data> {
        let path = self.node_path(id);
        let (&target, ancestors) = path.split_first().expect("nonempty node path");
        &mut children_mut(&mut self.roots, ancestors)[target]
    }

    fn parent_path(&self, parent: Option<&Id>) -> Vec<usize> {
        parent.map_or_else(Vec::new, |id| self.node_path(id))
    }

    fn shift_depths(&mut self, nodes: &[TreeNode<Id, Data>], old: usize, new: usize) {
        if old != new {
            for node in descendants(nodes) {
                let location = self
                    .locations
                    .get_mut(&node.id)
                    .expect("indexed descendant");
                location.depth = location.depth - old + new;
            }
        }
    }

    fn forget_nodes<'a>(&mut self, ids: impl IntoIterator<Item = &'a Id>) {
        for id in ids {
            self.locations.remove(id);
            self.expanded.remove(id);
            self.remove_load(id);
        }
    }

    pub(super) fn replace_children(
        &mut self,
        parent: Option<&Id>,
        children: Vec<TreeNode<Id, Data>>,
    ) -> Result<(), TreeViewError> {
        let mut next = self.next_element_key;
        let depth = parent.map_or(0, |id| self.locations[id].depth + 1);
        let mut incoming = index_nodes(&children, parent, depth, &self.locations, &mut next)?;
        if let Some(parent) = parent {
            if incoming
                .keys()
                .any(|id| self.locations.contains_key(id) && !self.is_descendant(id, parent))
            {
                return Err(TreeViewError::DuplicateNodeId);
            }
            self.remove_load(parent);
            self.locations
                .get_mut(parent)
                .expect("indexed parent")
                .is_branch = true;
        }

        let path = self.parent_path(parent);
        let mut old = mem::replace(children_mut(&mut self.roots, &path), children);
        let mut kept = Vec::new();
        while let Some(node) = old.pop() {
            // Leaves have no expansion or loads to clear when the entire index is replaced.
            if parent.is_none() && matches!(node.children, TreeChildren::Leaf) {
                continue;
            }
            let id = &node.id;
            let replacement = incoming.get(id);
            if let TreeChildren::Loaded(children) = node.children {
                if let Some(new) =
                    replacement.filter(|new| new.is_lazy && self.locations[id].is_lazy)
                {
                    // A collision invalidates the entire cache, including nested lazy branches.
                    if descendants(&children).any(|child| incoming.contains_key(&child.id)) {
                        self.forget_nodes(descendants(&children).map(|node| &node.id));
                    } else {
                        self.shift_depths(&children, self.locations[id].depth, new.depth);
                        self.reset_load(id);
                        for child in descendants(&children) {
                            self.reset_load(&child.id);
                            if parent.is_none() {
                                let (id, location) = self
                                    .locations
                                    .remove_entry(&child.id)
                                    .expect("indexed descendant");
                                incoming.insert(id, location);
                            }
                        }
                        kept.push((node.id, children));
                        continue;
                    }
                } else {
                    old.extend(children);
                }
            }
            if replacement.is_some_and(|new| new.is_branch) {
                self.remove_load(id);
            } else {
                self.forget_nodes([id]);
            }
        }
        self.next_element_key = next;
        if parent.is_none() {
            self.locations = incoming;
        } else {
            self.locations.extend(incoming);
        }
        for (id, children) in kept {
            self.node_mut(&id).children = TreeChildren::Loaded(children);
        }
        Ok(())
    }

    fn reset_load(&mut self, id: &Id) {
        if self.loads.contains_key(id) {
            self.remove_load(id);
            self.loads.insert(id.clone(), LoadState::Reload);
        }
    }
}

fn children_mut<'a, Id, Data>(
    mut nodes: &'a mut Vec<TreeNode<Id, Data>>,
    path: &[usize],
) -> &'a mut Vec<TreeNode<Id, Data>> {
    for &index in path.iter().rev() {
        let children = &mut nodes[index].children;
        if !matches!(children, TreeChildren::Loaded(_)) {
            *children = TreeChildren::Loaded(Vec::new());
        }
        let TreeChildren::Loaded(children) = children else {
            unreachable!()
        };
        nodes = children;
    }
    nodes
}
