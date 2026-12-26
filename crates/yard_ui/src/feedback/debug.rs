use super::Semantics;
use crate::{Button, IconButton, IconId};
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    App, Element, ElementId, FocusHandle, Global, Hsla, IntoElement, Pixels, RenderOnce,
    SharedString, Styled, Window, WindowId,
    accesskit::{Action, Node, NodeId, Role, Tree, TreeId, TreeUpdate},
    canvas,
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct SpinnerPaint {
    pub icon_id: IconId,
    pub svg: &'static [u8],
    pub size: Pixels,
    pub rotation_turns: f32,
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct CalloutPaint {
    pub icon_id: IconId,
    pub icon_color: Hsla,
    pub background: Hsla,
    pub border: Hsla,
}

pub(super) enum Paint {
    Spinner(ElementId, SpinnerPaint),
    Callout(ElementId, CalloutPaint),
}

struct Control {
    focus: FocusHandle,
    node: Node,
}

#[derive(Clone, Default)]
pub(super) struct ControlSlot(Rc<RefCell<Option<Control>>>);

pub(super) fn dismiss(
    button: IconButton,
    id: ElementId,
    label: SharedString,
) -> (impl IntoElement, ControlSlot) {
    let slot = ControlSlot::default();
    (
        RecordedDismiss {
            button,
            id,
            label,
            slot: slot.clone(),
        },
        slot,
    )
}

#[derive(IntoElement)]
struct RecordedDismiss {
    button: IconButton,
    id: ElementId,
    label: SharedString,
    slot: ControlSlot,
}

impl RenderOnce for RecordedDismiss {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut node = Node::new(Role::Button);
        node.set_label(self.label.as_ref());
        node.add_action(Action::Focus);
        node.add_action(Action::Click);
        let focus = crate::button::control_focus(&self.id, window, cx);
        self.slot.0.replace(Some(Control { focus, node }));
        self.button.render(window, cx).into_any_element()
    }
}

pub(super) fn button(button: Button) -> (impl IntoElement, ControlSlot) {
    let slot = ControlSlot::default();
    (
        RecordedButton {
            button,
            slot: slot.clone(),
        },
        slot,
    )
}

#[derive(IntoElement)]
struct RecordedButton {
    button: Button,
    slot: ControlSlot,
}

impl RenderOnce for RecordedButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.button.control_focus(window, cx);
        self.button
            .render_control(window, cx, move |button, window, cx| {
                let element = button.render(window, cx).into_element();
                if let Some(role) = element.a11y_role() {
                    let mut node = Node::new(role);
                    element.write_a11y_info(&mut node);
                    self.slot.0.replace(Some(Control { focus, node }));
                }
                element.into_any_element()
            })
    }
}

struct Record {
    semantics: Option<Semantics>,
    text: Option<(String, SharedString)>,
    paint: Option<Paint>,
    controls: Vec<Control>,
}

#[derive(Default)]
struct Records(RefCell<Vec<(WindowId, Weak<Record>)>>);

impl Global for Records {}

pub(super) fn record(
    semantics: Option<Semantics>,
    text: Option<(String, SharedString)>,
    paint: Option<Paint>,
    controls: impl IntoIterator<Item = ControlSlot>,
) -> impl IntoElement {
    let key = match &paint {
        Some(Paint::Spinner(..)) => "feedback-spinner-paint",
        _ => "feedback-debug",
    };
    let slots: Vec<_> = controls.into_iter().collect();
    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            let record = Rc::new(Record {
                semantics,
                text,
                paint,
                controls: slots.into_iter().filter_map(|slot| slot.0.take()).collect(),
            });
            // Let GPUI's frame state retain the record while the component stays mounted.
            window.with_global_id(key.into(), |id, window| {
                window.with_element_state(id, |_: Option<Rc<Record>>, _| ((), record.clone()));
            });
            let registry = match cx.try_global::<Records>() {
                Some(registry) => registry,
                None => cx.default_global::<Records>(),
            };
            let mut records = registry.0.borrow_mut();
            records.retain(|(_, record)| record.strong_count() > 0);
            records.push((window.window_handle().window_id(), Rc::downgrade(&record)));
        },
    )
    .absolute()
    .inset_0()
}

fn records(window: &Window, cx: &App) -> Vec<Rc<Record>> {
    let window_id = window.window_handle().window_id();
    let Some(records) = cx.try_global::<Records>() else {
        return Vec::new();
    };
    records
        .0
        .borrow()
        .iter()
        .filter(|(id, _)| *id == window_id)
        .filter_map(|(_, record)| record.upgrade())
        .collect()
}

#[doc(hidden)]
pub fn debug_visible_text(selector: &str, window: &Window, cx: &App) -> Option<SharedString> {
    records(window, cx).into_iter().find_map(|record| {
        let (key, text) = record.text.as_ref()?;
        (key == selector).then(|| text.clone())
    })
}

pub(super) fn spinner_paint(id: &ElementId, window: &Window, cx: &App) -> Option<SpinnerPaint> {
    records(window, cx)
        .into_iter()
        .find_map(|record| match record.paint.as_ref()? {
            Paint::Spinner(key, paint) if key == id => Some(paint.clone()),
            _ => None,
        })
}

pub(super) fn callout_paint(id: &ElementId, window: &Window, cx: &App) -> Option<CalloutPaint> {
    records(window, cx)
        .into_iter()
        .find_map(|record| match record.paint.as_ref()? {
            Paint::Callout(key, paint) if key == id => Some(paint.clone()),
            _ => None,
        })
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[doc(hidden)]
pub fn debug_a11y_snapshot(window: &Window, cx: &App) -> TreeUpdate {
    let root_id = NodeId(0);
    let mut root = Node::new(Role::Window);
    let mut nodes = Vec::new();
    let mut focus = root_id;
    for record in records(window, cx) {
        let Some(semantics) = &record.semantics else {
            continue;
        };
        let mut component = Node::new(semantics.role);
        semantics.write(&mut component);
        let component_index = nodes.len();
        let component_id = NodeId(component_index as u64 + 1);
        root.push_child(component_id);
        nodes.push((component_id, component));
        for control in &record.controls {
            let id = NodeId(nodes.len() as u64 + 1);
            nodes[component_index].1.push_child(id);
            if control.focus.is_focused(window) {
                focus = id;
            }
            nodes.push((id, control.node.clone()));
        }
        if let Some(node) = semantics.announcement() {
            let id = NodeId(nodes.len() as u64 + 1);
            nodes[component_index].1.push_child(id);
            nodes.push((id, node));
        }
    }
    nodes.push((root_id, root));
    TreeUpdate {
        nodes,
        focus,
        tree: Some(Tree::new(root_id)),
        tree_id: TreeId::ROOT,
    }
}
