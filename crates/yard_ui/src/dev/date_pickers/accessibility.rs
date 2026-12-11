use super::{DatePicker, State};
use chrono::{Datelike, NaiveDate};
use gpui::{
    App, Context, Div, ElementId, Entity, FocusHandle, Global, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, WindowId,
    accesskit::{Action, ActionData, Node, NodeId, Rect, Tree, TreeId, TreeUpdate},
    canvas,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub(super) const PICKER: NodeId = NodeId(1);
pub(super) const TRIGGER: NodeId = NodeId(2);
pub(super) const CLEAR: NodeId = NodeId(3);
pub(super) const DIALOG: NodeId = NodeId(4);
pub(super) const GRID: NodeId = NodeId(5);
pub(super) const PREV: NodeId = NodeId(6);
pub(super) const NEXT: NodeId = NodeId(7);
pub(super) const STATUS: NodeId = NodeId(8);
pub(super) const HEADER_ROW: NodeId = NodeId(9);
pub(super) const HEADING: NodeId = NodeId(10);
pub(super) const EDIT_STATUS: NodeId = NodeId(11);
pub(super) const APPLY: NodeId = NodeId(12);

pub(super) fn segment_id(index: usize) -> NodeId {
    NodeId(20 + index as u64)
}
pub(super) fn header_id(index: usize) -> NodeId {
    NodeId(30 + index as u64)
}
pub(super) fn row_id(index: usize) -> NodeId {
    NodeId(40 + index as u64)
}
pub(super) fn blank_id(index: usize) -> NodeId {
    NodeId(50 + index as u64)
}
pub(super) fn day_id(date: NaiveDate) -> NodeId {
    NodeId(100 + date.num_days_from_ce() as u64)
}

type Handler = Rc<dyn Fn(Option<&ActionData>, &mut Window, &mut App)>;

#[derive(Default)]
pub(super) struct Rendered {
    nodes: Vec<RenderedNode>,
}

struct RenderedNode {
    id: NodeId,
    parent: NodeId,
    node: Node,
    focus: Option<FocusHandle>,
    handlers: Vec<(Action, Handler)>,
}

pub(super) struct Semantic {
    rendered: Rc<RefCell<Rendered>>,
    entry: RenderedNode,
}

impl Semantic {
    pub(super) fn new(
        rendered: &Rc<RefCell<Rendered>>,
        id: NodeId,
        parent: NodeId,
        node: Node,
    ) -> Self {
        Self {
            rendered: rendered.clone(),
            entry: RenderedNode {
                id,
                parent,
                node,
                focus: None,
                handlers: Vec::new(),
            },
        }
    }

    pub(super) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.entry.focus = Some(focus.clone());
        self
    }

    pub(super) fn on_action(
        mut self,
        action: Action,
        handler: impl Fn(Option<&ActionData>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.entry.node.add_action(action);
        self.entry.handlers.push((action, Rc::new(handler)));
        self
    }

    pub(super) fn render(self, element: Stateful<Div>) -> Stateful<Div> {
        let mut node = self.entry.node.clone();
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
        for (action, handler) in &self.entry.handlers {
            let handler = handler.clone();
            element =
                element.on_a11y_action(*action, move |data, window, cx| handler(data, window, cx));
        }
        self.record(element)
    }

    // These bounds and actions come from the mounted element even when the test
    // platform cannot activate the native accessibility adapter.
    pub(super) fn record(self, element: Stateful<Div>) -> Stateful<Div> {
        element.relative().child(
            canvas(
                move |bounds, _, _| {
                    let mut entry = self.entry;
                    entry.node.set_bounds(Rect {
                        x0: f64::from(bounds.left().as_f32()),
                        y0: f64::from(bounds.top().as_f32()),
                        x1: f64::from(bounds.right().as_f32()),
                        y1: f64::from(bounds.bottom().as_f32()),
                    });
                    let mut rendered = self.rendered.borrow_mut();
                    if entry.id == PICKER {
                        rendered.nodes.clear();
                    }
                    if let Some(previous) = rendered.nodes.iter_mut().find(|old| old.id == entry.id)
                    {
                        *previous = entry;
                    } else {
                        rendered.nodes.push(entry);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }
}

impl DatePicker {
    /// Returns the picker accessibility elements mounted by the last frame.
    #[doc(hidden)]
    pub fn debug_a11y_snapshot(
        id: impl Into<ElementId>,
        window: &Window,
        cx: &App,
    ) -> Option<TreeUpdate> {
        let rendered = rendered(id.into(), window, cx)?;
        let snapshot = rendered.borrow().snapshot(window);
        Some(snapshot)
    }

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

impl Rendered {
    pub(super) fn snapshot(&self, window: &Window) -> TreeUpdate {
        let mut nodes: Vec<_> = self
            .nodes
            .iter()
            .map(|entry| (entry.id, entry.node.clone()))
            .collect();
        let focus = self
            .nodes
            .iter()
            .find(|entry| {
                entry
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.is_focused(window))
            })
            .map_or(PICKER, |entry| entry.id);
        for (id, node) in &mut nodes {
            node.set_children(
                self.nodes
                    .iter()
                    .filter(|entry| entry.id != *id && entry.parent == *id)
                    .map(|entry| entry.id)
                    .collect::<Vec<_>>(),
            );
        }
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(PICKER)),
            tree_id: TreeId::ROOT,
            focus,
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
            .nodes
            .iter()
            .find(|entry| entry.id == node)
            .and_then(|entry| entry.handlers.iter().find(|(kind, _)| *kind == action))
            .map(|(_, handler)| handler.clone());
        if let Some(handler) = handler {
            handler(data.as_ref(), window, cx);
            true
        } else {
            false
        }
    }
}

fn rendered(id: ElementId, window: &Window, cx: &App) -> Option<Rc<RefCell<Rendered>>> {
    let state = PickerRegistry::<State>::get(id, window, cx)?;
    Some(state.read(cx).rendered.clone())
}

type Registry<S> = HashMap<(WindowId, ElementId), WeakEntity<S>>;

pub(super) struct PickerRegistry<S>(Rc<RefCell<Registry<S>>>);

impl<S: 'static> Global for PickerRegistry<S> {}

impl<S> Default for PickerRegistry<S> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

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
