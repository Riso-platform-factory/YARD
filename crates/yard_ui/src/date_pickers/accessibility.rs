#[cfg(any(test, feature = "test-support"))]
use super::{DatePicker, State};
use gpui::{
    App, Div, IntoElement, Stateful, StatefulInteractiveElement, Window,
    accesskit::{Action, ActionData, Node},
};
#[cfg(any(test, feature = "test-support"))]
use gpui::{
    Bounds, Context, Element, ElementId, Entity, Global, GlobalElementId, InspectorElementId,
    LayoutId, ParentElement, Pixels, Styled, Subscription, WeakEntity, WindowId,
    accesskit::{NodeId, Role},
    canvas,
};
#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
use std::{cell::RefCell, rc::Rc};

pub(super) type Handler = Rc<dyn Fn(Option<&ActionData>, &mut Window, &mut App)>;

#[derive(Default)]
pub(super) struct Rendered {
    #[cfg(any(test, feature = "test-support"))]
    actions: HashMap<NodeId, Vec<(Action, Handler)>>,
}

pub(super) struct Semantic {
    #[cfg(any(test, feature = "test-support"))]
    rendered: Option<Rc<RefCell<Rendered>>>,
    node: Node,
    handlers: Vec<(Action, Handler)>,
}

impl Semantic {
    pub(super) fn new(node: Node) -> Self {
        Self {
            #[cfg(any(test, feature = "test-support"))]
            rendered: None,
            node,
            handlers: Vec::new(),
        }
    }

    pub(super) fn root(rendered: &Rc<RefCell<Rendered>>, node: Node) -> Self {
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = rendered;
        Self {
            #[cfg(any(test, feature = "test-support"))]
            rendered: Some(rendered.clone()),
            node,
            handlers: Vec::new(),
        }
    }

    pub(super) fn on_action(
        mut self,
        action: Action,
        handler: impl Fn(Option<&ActionData>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.node.add_action(action);
        self.handlers.push((action, Rc::new(handler)));
        self
    }

    pub(super) fn render(self, element: Stateful<Div>) -> Stateful<Div> {
        let (element, _) = self.attach(element);
        element
    }

    pub(super) fn attach(self, element: Stateful<Div>) -> (Stateful<Div>, Vec<(Action, Handler)>) {
        let mut node = self.node;
        let mut element = element
            .role(node.role())
            .a11y_synthetic_children(move |builder| {
                let native = builder.parent_node();
                if let Some(bounds) = native.bounds() {
                    node.set_bounds(bounds);
                }
                node.set_children(native.children().to_vec());
                if native.supports_action(Action::Focus) {
                    node.add_action(Action::Focus);
                }
                *native = node;
            });
        for (action, handler) in &self.handlers {
            let handler = handler.clone();
            element =
                element.on_a11y_action(*action, move |data, window, cx| handler(data, window, cx));
        }
        #[cfg(any(test, feature = "test-support"))]
        let element = match self.rendered {
            Some(rendered) => Self::record(rendered, element),
            None => element,
        };
        (element, self.handlers)
    }

    // Clears stale drawn-node action handlers whenever the picker root prepaints.
    #[cfg(any(test, feature = "test-support"))]
    fn record(rendered: Rc<RefCell<Rendered>>, element: Stateful<Div>) -> Stateful<Div> {
        element.relative().child(
            canvas(
                move |_, _, _| {
                    rendered.borrow_mut().clear();
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn track_actions(
    rendered: &Rc<RefCell<Rendered>>,
    handlers: Vec<(Action, Handler)>,
    element: Stateful<Div>,
) -> impl IntoElement + use<> {
    RecordedElement {
        element,
        rendered: rendered.clone(),
        handlers,
    }
}

#[cfg(not(any(test, feature = "test-support")))]
pub(super) fn track_actions(
    _: &Rc<RefCell<Rendered>>,
    _: Vec<(Action, Handler)>,
    element: Stateful<Div>,
) -> impl IntoElement + use<> {
    element
}

#[cfg(any(test, feature = "test-support"))]
fn resolve_node_id(path: &[ElementId], window: &mut Window) -> NodeId {
    match path {
        [] => unreachable!("button path is non-empty"),
        [last] => window.with_global_id(last.clone(), |id, _| {
            crate::a11y_producer::node_id(Some(id))
        }),
        [first, rest @ ..] => window.with_id(first.clone(), |window| resolve_node_id(rest, window)),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn record_button_click(
    rendered: &Rc<RefCell<Rendered>>,
    path: Vec<ElementId>,
    handler: Option<impl Fn(&mut Window, &mut App) + 'static>,
    wrapper: Stateful<Div>,
) -> Stateful<Div> {
    let rendered = rendered.clone();
    let handler = handler.map(|handler| {
        Rc::new(
            move |_: Option<&ActionData>, window: &mut Window, cx: &mut App| handler(window, cx),
        ) as Handler
    });
    wrapper.relative().child(
        canvas(
            move |_, window, _| {
                let id = resolve_node_id(&path, window);
                rendered.borrow_mut().set_actions(
                    id,
                    handler.into_iter().map(|h| (Action::Click, h)).collect(),
                );
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

#[cfg(any(test, feature = "test-support"))]
struct RecordedElement<E> {
    element: E,
    rendered: Rc<RefCell<Rendered>>,
    handlers: Vec<(Action, Handler)>,
}

#[cfg(any(test, feature = "test-support"))]
impl<E: Element> Element for RecordedElement<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(id) = id {
            self.rendered.borrow_mut().set_actions(
                crate::a11y_producer::node_id(Some(id)),
                self.handlers.clone(),
            );
        }
        self.element
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut Node) {
        self.element.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl DatePicker {
    /// Uses the same callback registered on the element for accessibility.
    #[doc(hidden)]
    pub fn dispatch_a11y_action(
        id: impl Into<ElementId>,
        node: NodeId,
        action: Action,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(rendered) = rendered(id.into(), window, cx) else {
            return false;
        };
        Rendered::dispatch(&rendered, node, action, data, window, cx)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Rendered {
    pub(super) fn clear(&mut self) {
        self.actions.clear();
    }

    pub(super) fn set_actions(&mut self, id: NodeId, handlers: Vec<(Action, Handler)>) {
        if handlers.is_empty() {
            self.actions.remove(&id);
        } else {
            self.actions.insert(id, handlers);
        }
    }

    pub(super) fn dispatch(
        rendered: &Rc<RefCell<Self>>,
        node: NodeId,
        action: Action,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let handler = rendered
            .borrow()
            .actions
            .get(&node)
            .and_then(|handlers| handlers.iter().find(|(kind, _)| *kind == action))
            .map(|(_, handler)| handler.clone());
        if let Some(handler) = handler {
            handler(data.as_ref(), window, cx);
            true
        } else {
            false
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn rendered(id: ElementId, window: &Window, cx: &App) -> Option<Rc<RefCell<Rendered>>> {
    let state = PickerRegistry::<State>::get(id, window, cx)?;
    Some(state.read(cx).rendered.clone())
}

#[cfg(any(test, feature = "test-support"))]
type Registry<S> = HashMap<(WindowId, ElementId), WeakEntity<S>>;

#[cfg(any(test, feature = "test-support"))]
pub(super) struct PickerRegistry<S>(Rc<RefCell<Registry<S>>>);

#[cfg(any(test, feature = "test-support"))]
impl<S: 'static> Global for PickerRegistry<S> {}

#[cfg(any(test, feature = "test-support"))]
impl<S> Default for PickerRegistry<S> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<S: 'static> PickerRegistry<S> {
    pub(super) fn register(id: ElementId, window: &Window, cx: &mut Context<S>) -> Subscription {
        let key = (window.window_handle().window_id(), id);
        let registry = cx.default_global::<Self>().0.clone();
        let weak = cx.weak_entity();
        registry.borrow_mut().insert(key.clone(), weak.clone());
        Subscription::new(move || {
            let mut registry = registry.borrow_mut();
            if registry.get(&key) == Some(&weak) {
                registry.remove(&key);
            }
        })
    }

    pub(super) fn get(id: ElementId, window: &Window, cx: &App) -> Option<Entity<S>> {
        cx.try_global::<Self>()?
            .0
            .borrow()
            .get(&(window.window_handle().window_id(), id))?
            .upgrade()
    }
}
