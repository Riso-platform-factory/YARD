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

pub fn main_landmark_label(nodes: &[(NodeId, Node)]) -> Option<&str> {
    let landmarks: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Main)
        .collect();
    assert_eq!(landmarks.len(), 1, "one Main landmark");
    landmarks[0].1.label()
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

pub struct FrameRecorder;

impl gpui::Render for FrameRecorder {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        record_frame(window, cx);
        gpui::Empty
    }
}

pub fn live_announcements(tree: &TreeUpdate) -> Vec<String> {
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            let live = node.live()?;
            if live == gpui::accesskit::Live::Off {
                return None;
            }
            assert_eq!(live, gpui::accesskit::Live::Polite);
            assert_eq!(node.role(), Role::Status);
            Some(node.label().expect("announcement text").to_owned())
        })
        .collect()
}

pub fn last_tree(window: &gpui::Window) -> TreeUpdate {
    window
        .last_a11y_tree_update()
        .expect("drawn accessibility tree")
        .clone()
}

pub fn text_nodes(window: &gpui::Window) -> Vec<(NodeId, Node)> {
    last_tree(window)
        .nodes
        .into_iter()
        .filter(|(_, node)| {
            matches!(node.role(), Role::Heading | Role::Status | Role::Label)
                && node.label().is_some()
        })
        .collect()
}

pub fn announcements(visual: &mut VisualTestContext) -> Vec<String> {
    visual.update(|window, _| {
        live_announcements(
            window
                .last_a11y_tree_update()
                .expect("drawn accessibility tree"),
        )
    })
}

pub fn next_announcement(cx: &gpui::TestAppContext, visual: &mut VisualTestContext) -> Vec<String> {
    take_frames(visual);
    while cx.executor().tick() {
        let published: Vec<_> = take_frames(visual)
            .iter()
            .flat_map(live_announcements)
            .collect();
        if !published.is_empty() {
            return published;
        }
    }
    panic!("the active list did not publish an announcement");
}
