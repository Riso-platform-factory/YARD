use gpui::{
    accesskit::{Node, NodeId},
    *,
};
use std::hash::{Hash, Hasher};

type Nodes = Vec<(NodeId, Node)>;
type Prepare = Box<dyn FnMut(NodeId, &mut Node, &mut Window, &mut App) -> Nodes>;
type BeforeLayout<E> = Box<dyn FnOnce(&mut E, &mut Window, &mut App)>;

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
pub struct Produced<E> {
    element: E,
    prepare: Prepare,
    before_layout: Option<BeforeLayout<E>>,
    identity: Option<(ElementId, Role)>,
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
/// Wraps an element so its AccessKit node and children are produced from live state.
pub fn produce<E: Element>(
    element: E,
    prepare: impl FnMut(NodeId, &mut Node, &mut Window, &mut App) -> Nodes + 'static,
) -> Produced<E> {
    Produced {
        element,
        prepare: Box::new(prepare),
        before_layout: None,
        identity: None,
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

    pub(crate) fn identity(mut self, id: ElementId, role: Role) -> Self {
        self.identity = Some((id, role));
        self
    }

    pub(crate) fn before_layout(
        mut self,
        hook: impl FnOnce(&mut E, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.before_layout = Some(Box::new(hook));
        self
    }
}
impl<E: Element> Element for Produced<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.identity
            .as_ref()
            .map(|(id, _)| id.clone())
            .or_else(|| self.element.id())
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
        if let Some(hook) = self.before_layout.take() {
            hook(&mut self.element, w, cx);
        }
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
        if w.is_a11y_active() {
            let mut node = Node::new(self.a11y_role().unwrap_or(Role::GenericContainer));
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
        self.identity
            .as_ref()
            .map(|(_, role)| *role)
            .or_else(|| self.element.a11y_role())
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
