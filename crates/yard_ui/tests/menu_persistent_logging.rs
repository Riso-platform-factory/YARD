#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{IntoElement, TestAppContext, div, point, px};
use std::sync::{Arc, Mutex};
use support::Fixture;
use tracing::{
    Event, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*};
use yard_ui::Menu;

const LABELS: [&str; 2] = ["private-column-781", "private-column-452"];

#[derive(Default)]
struct Capture {
    runs: usize,
    closes: usize,
}

impl Visit for Capture {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let value = format!("{value:?}");
        for label in LABELS {
            assert!(!value.contains(label) && !field.name().contains(label));
        }
        if field.name() == "message" && value.contains("closed menu") {
            self.closes += 1;
        }
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl<S: Subscriber> Layer<S> for Trace {
    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
        let mut capture = self.0.lock().unwrap();
        let name = attrs.metadata().name();
        assert!(LABELS.iter().all(|label| !name.contains(label)));
        capture.runs += usize::from(name == "menu-run");
        attrs.record(&mut *capture);
    }

    fn on_record(&self, _: &Id, values: &Record<'_>, _: Context<'_, S>) {
        values.record(&mut *self.0.lock().unwrap());
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        event.record(&mut *self.0.lock().unwrap());
    }
}

#[gpui::test]
fn each_check_logs_one_run_without_closing_or_exposing_labels(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    let trace = Trace::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        fixture.visual.update(|window, cx| {
            Menu::persistent("columns", window, cx, |menu, _, _| {
                LABELS
                    .into_iter()
                    .fold(menu, |menu, label| menu.check(label, false, |_, _| {}))
            })
            .open(window, cx, point(px(20.), px(20.)));
        });
        fixture.draw();
        for (index, key) in ["enter", "space"].into_iter().enumerate() {
            if index > 0 {
                fixture.key("down");
            }
            fixture.key(key);
            let capture = trace.0.lock().unwrap();
            assert_eq!(capture.runs, index + 1, "one menu-run per choice");
            assert_eq!(capture.closes, 0, "closed menu before dismissal");
        }
        fixture.key("escape");
        assert_eq!(trace.0.lock().unwrap().closes, 1);
    });
}
