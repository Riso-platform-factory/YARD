use gpui::{AnyElement, App, Div, Stateful};
use std::{any::Any, collections::HashSet};

#[derive(Default)]
struct ReportedRoots(HashSet<&'static str>);
impl gpui::Global for ReportedRoots {}

pub(crate) fn stateful_div_mut<'a>(
    element: &'a mut dyn Any,
    component: &'static str,
    cx: &mut App,
) -> Option<&'a mut Stateful<Div>> {
    check_stateful_div(element.downcast_mut(), component, cx)
}

// AnyElement's own downcast reaches the drawable inside the wrapper.
pub(crate) fn stateful_div_any_mut<'a>(
    element: &'a mut AnyElement,
    component: &'static str,
    cx: &mut App,
) -> Option<&'a mut Stateful<Div>> {
    check_stateful_div(element.downcast_mut(), component, cx)
}

fn check_stateful_div<'a>(
    root: Option<&'a mut Stateful<Div>>,
    component: &'static str,
    cx: &mut App,
) -> Option<&'a mut Stateful<Div>> {
    if root.is_none() {
        if cx.default_global::<ReportedRoots>().0.insert(component) {
            log::error!("Unexpected Zed root for {component}");
        }
        tracing::trace!(component, "unexpected Zed root");
    }
    root
}
