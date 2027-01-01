use crate::IconId;
use gpui::{
    App, ElementId, Global, Hsla, IntoElement, Pixels, SharedString, Styled, Window, WindowId,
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

struct Record {
    text: Option<(String, SharedString)>,
    paint: Option<Paint>,
}

#[derive(Default)]
struct Records(RefCell<Vec<(WindowId, Weak<Record>)>>);

impl Global for Records {}

pub(super) fn record(
    text: Option<(String, SharedString)>,
    paint: Option<Paint>,
) -> impl IntoElement {
    let key = match &paint {
        Some(Paint::Spinner(..)) => "feedback-spinner-paint",
        _ => "feedback-debug",
    };
    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            let record = Rc::new(Record { text, paint });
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
