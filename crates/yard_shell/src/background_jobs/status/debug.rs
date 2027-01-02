use gpui::{App, Global, IntoElement, SharedString, Styled, Window, WindowId, canvas};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

struct Record {
    selector: String,
    text: SharedString,
}

type ToastLabel = RefCell<Option<SharedString>>;

#[derive(Default)]
struct ViewRecords {
    elements: Vec<(WindowId, Weak<Record>)>,
    toasts: Vec<(WindowId, Weak<ToastLabel>)>,
}

impl Global for ViewRecords {}

pub(super) fn record(selector: impl Into<String>, text: SharedString) -> impl IntoElement {
    let record = Rc::new(Record {
        selector: selector.into(),
        text,
    });
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, cx| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            if visible.size.width < bounds.size.width || visible.size.height < bounds.size.height {
                return;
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

pub(super) fn toast_action_label(window: &Window, cx: &mut App) -> Rc<ToastLabel> {
    let shown = Rc::new(ToastLabel::default());
    let toasts = &mut cx.default_global::<ViewRecords>().toasts;
    toasts.retain(|(_, label)| label.strong_count() > 0);
    toasts.push((window.window_handle().window_id(), Rc::downgrade(&shown)));
    shown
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
        .find(|record| record.selector == selector)
        .map(|record| record.text.clone())
}
