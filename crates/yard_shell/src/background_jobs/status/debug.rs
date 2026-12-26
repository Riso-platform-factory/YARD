use super::Delivery;
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    App, Div, Element, FocusHandle, Global, IntoElement, ParentElement, SharedString, Stateful,
    Styled, Window, WindowId,
    accesskit::{Node, NodeId, Role, Tree, TreeId, TreeUpdate},
    canvas,
};
use std::{
    cell::{Cell, RefCell},
    hash::{DefaultHasher, Hash, Hasher},
    rc::{Rc, Weak},
};
use yard_i18n::t;

struct Record {
    selector: String,
    text: Option<SharedString>,
    node: Option<Node>,
    focus: Option<FocusHandle>,
    publication: Option<Rc<Cell<Delivery>>>,
}

type ToastLabel = RefCell<Option<SharedString>>;

#[derive(Default)]
struct ViewRecords {
    elements: Vec<(WindowId, Weak<Record>)>,
    toasts: Vec<(WindowId, Weak<ToastLabel>)>,
}

impl Global for ViewRecords {}

pub(super) fn record(
    selector: impl Into<String>,
    text: Option<SharedString>,
    node: Option<Node>,
    focus: Option<FocusHandle>,
) -> impl IntoElement {
    paint(Record {
        selector: selector.into(),
        text,
        node,
        focus,
        publication: None,
    })
}

pub(super) fn announcement(
    selector: &str,
    node: Node,
    published: Rc<Cell<Delivery>>,
) -> impl IntoElement {
    paint(Record {
        selector: selector.to_owned(),
        text: None,
        node: Some(node),
        focus: None,
        publication: Some(published),
    })
}

pub(super) fn element(
    element: Stateful<Div>,
    selector: impl Into<String>,
    text: Option<SharedString>,
    focus: Option<FocusHandle>,
) -> Stateful<Div> {
    let node = element.a11y_role().map(|role| {
        let mut node = Node::new(role);
        element.write_a11y_info(&mut node);
        node
    });
    element.child(record(selector, text, node, focus))
}

fn paint(record: Record) -> impl IntoElement {
    let record = Rc::new(record);
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, cx| {
            if let Some(publication) = &record.publication {
                // The test platform has no native accessibility consumer.
                if cx.is_test()
                    && !window.is_a11y_active()
                    && window.is_window_active()
                    && publication.get() == Delivery::Pending
                {
                    publication.set(Delivery::Published);
                }
                if publication.get() != Delivery::Published {
                    return;
                }
            }
            if record.node.is_none() && record.text.is_some() {
                let visible = bounds.intersect(&window.content_mask().bounds);
                if visible.size.width < bounds.size.width
                    || visible.size.height < bounds.size.height
                {
                    return;
                }
            }
            let window_id = window.window_handle().window_id();
            window.with_global_id(
                SharedString::from(format!("jobs-debug-{}", record.selector)).into(),
                |id, window| {
                    window.with_element_state(id, |_: Option<Rc<Record>>, _| ((), record.clone()));
                },
            );
            let records = &mut cx.default_global::<ViewRecords>().elements;
            records.retain(|(id, weak)| {
                weak.upgrade()
                    .is_some_and(|old| *id != window_id || old.selector != record.selector)
            });
            records.push((window_id, Rc::downgrade(&record)));
        },
    )
    .absolute()
    .inset_0()
}

pub(super) fn toast_action_label(
    window: &Window,
    cx: &mut App,
) -> impl Fn(&App) -> SharedString + use<> {
    let shown = Rc::new(ToastLabel::default());
    let toasts = &mut cx.default_global::<ViewRecords>().toasts;
    toasts.retain(|(_, label)| label.strong_count() > 0);
    toasts.push((window.window_handle().window_id(), Rc::downgrade(&shown)));
    move |cx| {
        let label = t(cx, "yard_shell.background_jobs.show_jobs");
        shown.replace(Some(label.clone()));
        label
    }
}

#[doc(hidden)]
pub fn background_jobs_debug_visible_text(
    selector: &str,
    window: &Window,
    cx: &App,
) -> Option<SharedString> {
    let window_id = window.window_handle().window_id();
    let records = cx.try_global::<ViewRecords>()?;
    if selector == "TOAST-ACTION" {
        return records
            .toasts
            .iter()
            .filter(|(id, _)| *id == window_id)
            .filter_map(|(_, label)| label.upgrade())
            .find_map(|label| label.borrow().clone());
    }
    records
        .elements
        .iter()
        .filter(|(id, _)| *id == window_id)
        .filter_map(|(_, record)| record.upgrade())
        .find_map(|record| {
            (record.selector == selector)
                .then(|| record.text.clone())
                .flatten()
        })
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[doc(hidden)]
pub fn background_jobs_debug_a11y_snapshot(window: &Window, cx: &App) -> TreeUpdate {
    let window_id = window.window_handle().window_id();
    let root_id = NodeId(0);
    let mut root = Node::new(Role::Window);
    let mut nodes = Vec::new();
    let mut focus = root_id;
    if let Some(records) = cx.try_global::<ViewRecords>() {
        for record in records
            .elements
            .iter()
            .filter(|(id, _)| *id == window_id)
            .filter_map(|(_, record)| record.upgrade())
        {
            if let Some(node) = &record.node {
                let mut hash = DefaultHasher::new();
                record.selector.hash(&mut hash);
                let id = NodeId(hash.finish());
                if record
                    .focus
                    .as_ref()
                    .is_some_and(|handle| handle.contains_focused(window, cx))
                {
                    focus = id;
                }
                root.push_child(id);
                nodes.push((id, node.clone()));
            }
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
