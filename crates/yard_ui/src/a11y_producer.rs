//! Nodes prepared once for both GPUI and headless inspection.
use gpui::{
    accesskit::{Node, NodeId, TreeId, TreeUpdate},
    *,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
};

type Nodes = Vec<(NodeId, Node)>;
type Prepare = Box<dyn FnMut(NodeId, &mut Node, &mut Window, &mut App) -> Nodes>;
#[derive(Default)]
struct Recording {
    enabled: bool,
    pending: Nodes,
    pending_ids: HashSet<NodeId>,
    updates: Vec<TreeUpdate>,
    latest: Nodes,
    scheduled: bool,
}
#[derive(Default)]
struct Recordings(RefCell<HashMap<WindowId, Recording>>);
impl Global for Recordings {}

pub(crate) fn recording(window: &Window, cx: &App) -> bool {
    cx.is_test()
        && cx.try_global::<Recordings>().is_some_and(|r| {
            r.0.borrow()
                .get(&window.window_handle().window_id())
                .is_some_and(|r| r.enabled)
        })
}
pub(crate) fn active(window: &Window, cx: &App) -> bool {
    window.is_a11y_active() || recording(window, cx)
}
fn update(nodes: Nodes) -> TreeUpdate {
    // GPUI owns the window root, assembled parent links and tree focus.
    // NodeId(0) is an unavailable-focus sentinel, never a manufactured node.
    TreeUpdate {
        nodes,
        tree: None,
        tree_id: TreeId::ROOT,
        focus: NodeId(0),
    }
}
fn finish(r: &mut Recording) {
    if !r.pending.is_empty() {
        r.latest = r.pending.clone();
        if r.enabled {
            r.updates.push(update(std::mem::take(&mut r.pending)));
        } else {
            r.pending.clear();
        }
    }
    r.pending_ids.clear();
    r.scheduled = false;
}
pub(crate) fn record(window: &Window, cx: &mut App, nodes: Nodes) {
    if !recording(window, cx) {
        return;
    }
    tracing::trace!(count = nodes.len(), "recording accessibility nodes");
    let recordings = cx.default_global::<Recordings>();
    let mut recordings = recordings.0.borrow_mut();
    let r = recordings
        .entry(window.window_handle().window_id())
        .or_default();
    // Direct test draws do not deliver platform frame callbacks. Seeing the same
    // production element again also marks a new draw, without inventing nodes.
    if nodes.iter().any(|(id, _)| r.pending_ids.contains(id)) {
        finish(r);
    }
    r.pending_ids.extend(nodes.iter().map(|(id, _)| *id));
    r.pending.extend(nodes);
    let schedule = !r.scheduled;
    r.scheduled = true;
    drop(recordings);
    if schedule {
        // Flush after this draw's window update, without requesting another frame.
        window.defer(cx, |window, cx| {
            if let Some(rs) = cx.try_global::<Recordings>()
                && let Some(r) =
                    rs.0.borrow_mut()
                        .get_mut(&window.window_handle().window_id())
            {
                finish(r);
            }
        });
    }
}
#[doc(hidden)]
pub fn debug_production_a11y_snapshot(window: &Window, cx: &App) -> TreeUpdate {
    let nodes = cx
        .try_global::<Recordings>()
        .and_then(|rs| {
            rs.0.borrow()
                .get(&window.window_handle().window_id())
                .map(|r| {
                    if r.pending.is_empty() {
                        r.latest.clone()
                    } else {
                        r.pending.clone()
                    }
                })
        })
        .unwrap_or_default();
    update(nodes)
}
// TODO(a11y-headless-capture): tests see the nodes yard_ui hands to GPUI, not the tree GPUI publishes. Needs GPUI test-window support to activate and drain real updates.
// https://github.com/Riso-platform-factory/YARD/issues/82
#[doc(hidden)]
pub fn debug_enable_production_a11y(window: &mut Window, cx: &mut App) {
    if !cx.is_test() {
        return;
    }
    cx.default_global::<Recordings>().0.borrow_mut().insert(
        window.window_handle().window_id(),
        Recording {
            enabled: true,
            ..Recording::default()
        },
    );
    window.refresh();
}
// TODO(a11y-headless-capture): tests see the nodes yard_ui hands to GPUI, not the tree GPUI publishes. Needs GPUI test-window support to activate and drain real updates.
// https://github.com/Riso-platform-factory/YARD/issues/82
#[doc(hidden)]
pub fn debug_take_production_a11y_updates(window: &mut Window, cx: &mut App) -> Vec<TreeUpdate> {
    if !recording(window, cx) {
        return Vec::new();
    }
    let rs = cx.default_global::<Recordings>();
    let mut rs = rs.0.borrow_mut();
    let Some(r) = rs.get_mut(&window.window_handle().window_id()) else {
        return Vec::new();
    };
    finish(r);
    std::mem::take(&mut r.updates)
}

/// The identity GPUI derives from its cached element path hash.
pub(crate) fn node_id(id: Option<&GlobalElementId>) -> NodeId {
    #[derive(Default)]
    struct Cached(u64);
    impl Hasher for Cached {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, _: &[u8]) {
            unreachable!("GPUI hashes its cached u64")
        }
        fn write_u64(&mut self, value: u64) {
            self.0 = value;
        }
    }
    let mut hash = Cached::default();
    if let Some(id) = id {
        id.hash(&mut hash);
    }
    NodeId(hash.finish())
}
pub(crate) fn synthetic(parent: NodeId, key: impl Hash) -> NodeId {
    let mut hash = std::hash::DefaultHasher::new();
    parent.0.hash(&mut hash);
    key.hash(&mut hash);
    NodeId(hash.finish())
}
/// An element whose prepared payload is used unchanged by GPUI and recording.
pub struct Produced<E> {
    element: E,
    prepare: Prepare,
    id: NodeId,
    node: Option<Node>,
    children: Nodes,
    explicit_child_order: bool,
}

#[cfg(test)]
impl<E: gpui::Styled> Produced<E> {
    pub(crate) fn test_mouse_cursor(&mut self) -> Option<gpui::CursorStyle> {
        self.element.style().mouse_cursor
    }
}
#[doc(hidden)]
pub fn produce<E: Element>(
    element: E,
    prepare: impl FnMut(NodeId, &mut Node, &mut Window, &mut App) -> Nodes + 'static,
) -> Produced<E> {
    Produced {
        element,
        prepare: Box::new(prepare),
        id: NodeId(0),
        node: None,
        children: Vec::new(),
        explicit_child_order: false,
    }
}
impl<E> Produced<E> {
    /// Uses the prepared parent's child order after publishing synthetic nodes.
    /// Other producers retain GPUI's assembled children followed by synthetic children.
    pub fn with_explicit_child_order(mut self) -> Self {
        self.explicit_child_order = true;
        self
    }
}
impl<E: Element> IntoElement for Produced<E> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl<E: Element> Element for Produced<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.id = node_id(id);
        self.element.request_layout(id, inspector, w, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = self.element.prepaint(id, inspector, bounds, layout, w, cx);
        if active(w, cx) {
            let mut node = Node::new(self.element.a11y_role().unwrap_or(Role::GenericContainer));
            self.element.write_a11y_info(&mut node);
            let scale = w.scale_factor();
            node.set_bounds(gpui::accesskit::Rect {
                x0: (f32::from(bounds.origin.x) * scale) as f64,
                y0: (f32::from(bounds.origin.y) * scale) as f64,
                x1: (f32::from(bounds.origin.x + bounds.size.width) * scale) as f64,
                y1: (f32::from(bounds.origin.y + bounds.size.height) * scale) as f64,
            });
            self.children = (self.prepare)(self.id, &mut node, w, cx);
            tracing::trace!(
                count = self.children.len() + 1,
                "prepared accessibility nodes"
            );
            if recording(w, cx) {
                let mut payload = self.children.clone();
                payload.push((self.id, node.clone()));
                record(w, cx, payload);
            }
            self.node = Some(node);
        }
        state
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, layout, state, w, cx);
    }
    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }
    fn write_a11y_info(&self, node: &mut Node) {
        if let Some(prepared) = &self.node {
            *node = prepared.clone();
        } else {
            self.element.write_a11y_info(node);
        }
    }
    fn a11y_synthetic_children(
        &mut self,
        state: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(state, builder);
        if let Some(prepared) = &self.node {
            let children = builder.parent_node().children().to_vec();
            *builder.parent_node() = prepared.clone();
            builder.parent_node().set_children(children);
        }
        for (id, node) in &self.children {
            builder.push_child(*id, node.clone());
        }
        if self.explicit_child_order
            && let Some(prepared) = &self.node
        {
            // push_child appends to the native parent. Restore the exact order
            // recorded from the prepared payload, including virtualized options.
            builder
                .parent_node()
                .set_children(prepared.children().to_vec());
        }
    }
}
