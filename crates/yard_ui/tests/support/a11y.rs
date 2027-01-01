use gpui::{
    VisualTestContext,
    accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate},
};

#[derive(Default)]
struct WindowFrames {
    latest_taken: bool,
    pending: Vec<TreeUpdate>,
}

#[derive(Default)]
struct DrawnFrames(std::collections::HashMap<gpui::WindowId, WindowFrames>);
impl gpui::Global for DrawnFrames {}

/// Called by the test host before rendering, before GPUI replaces the previous frame.
pub fn record_frame(window: &gpui::Window, cx: &mut gpui::App) {
    let Some(tree) = window.last_a11y_tree_update() else {
        return;
    };
    let frames = cx
        .default_global::<DrawnFrames>()
        .0
        .entry(window.window_handle().window_id())
        .or_default();
    if !frames.latest_taken {
        frames.pending.push(tree.clone());
    }
    frames.latest_taken = false;
}

pub fn take_frames(visual: &mut VisualTestContext) -> Vec<TreeUpdate> {
    visual.update(|window, cx| {
        let frames = cx
            .default_global::<DrawnFrames>()
            .0
            .entry(window.window_handle().window_id())
            .or_default();
        if !frames.latest_taken
            && let Some(tree) = window.last_a11y_tree_update()
        {
            frames.pending.push(tree.clone());
        }
        frames.latest_taken = true;
        std::mem::take(&mut frames.pending)
    })
}

pub fn draw_tree(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.simulate_accessibility_activation();
    draw_active_tree(visual)
}

/// Draws without pumping the executor, preserving pending background work.
pub fn draw_active_tree(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.last_a11y_tree_update().expect("a11y update").clone()
    })
}

pub fn root_id(tree: &TreeUpdate) -> NodeId {
    tree.tree.as_ref().expect("AccessKit tree info").root
}

pub fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    tree.nodes
        .iter()
        .find_map(|(candidate, n)| (*candidate == id).then_some(n))
        .unwrap_or_else(|| panic!("missing AccessKit node {id:?}"))
}

pub fn descendants(tree: &TreeUpdate, parent: NodeId) -> Vec<(NodeId, &Node)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = node(tree, parent)
        .children()
        .iter()
        .rev()
        .copied()
        .collect();
    while let Some(id) = stack.pop() {
        let current = node(tree, id);
        out.push((id, current));
        stack.extend(current.children().iter().rev().copied());
    }
    out
}

pub fn find_in<'a>(
    tree: &'a TreeUpdate,
    parent: NodeId,
    role: Role,
    label: &str,
) -> (NodeId, &'a Node) {
    let items = descendants(tree, parent);
    items
        .iter()
        .copied()
        .find(|(_, n)| n.role() == role && n.label() == Some(label))
        .unwrap_or_else(|| panic!("missing ({role:?}, {label:?}) under {parent:?}"))
}

pub fn find_by_role(tree: &TreeUpdate, role: Role) -> (NodeId, &Node) {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == role)
        .map(|(id, n)| (*id, n))
        .unwrap_or_else(|| panic!("missing AccessKit node with role {role:?}"))
}

pub fn parent_of(tree: &TreeUpdate, target: NodeId) -> Option<NodeId> {
    tree.nodes
        .iter()
        .find_map(|(id, n)| n.children().contains(&target).then_some(*id))
}

pub fn ancestors(tree: &TreeUpdate, mut id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    while let Some(parent) = parent_of(tree, id) {
        assert!(!out.contains(&parent), "cycle in accessibility parents");
        out.push(parent);
        id = parent;
    }
    out
}

pub fn has_ancestor(tree: &TreeUpdate, mut current: NodeId, role: Role, label: &str) -> bool {
    loop {
        let n = node(tree, current);
        if n.role() == role && n.label() == Some(label) {
            return true;
        }
        let Some(parent) = parent_of(tree, current) else {
            return false;
        };
        current = parent;
    }
}

pub fn focused_node(tree: &TreeUpdate) -> (NodeId, &Node) {
    (tree.focus, node(tree, tree.focus))
}

pub fn active_descendant(tree: &TreeUpdate, container: NodeId) -> Option<(NodeId, &Node)> {
    let id = node(tree, container).active_descendant()?;
    Some((id, node(tree, id)))
}

pub fn subtree(tree: &TreeUpdate, root: NodeId) -> TreeUpdate {
    let mut nodes = vec![(root, node(tree, root).clone())];
    nodes.extend(
        descendants(tree, root)
            .into_iter()
            .map(|(id, n)| (id, n.clone())),
    );
    let focus = if nodes.iter().any(|(id, _)| *id == tree.focus) {
        tree.focus
    } else {
        root
    };
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root)),
        tree_id: TreeId::ROOT,
        focus,
    }
}
