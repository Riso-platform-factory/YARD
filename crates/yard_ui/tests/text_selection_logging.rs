// Alone in this binary so other tests cannot race on the pointer selection callsites.
#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod text_area_support;

use gpui::{Modifiers, MouseButton, MouseDownEvent, TestAppContext};
use std::sync::{Arc, Mutex};
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*};
use yard_ui::TextArea;

const TEXT: &str = "privateAlpha privateBeta";

#[derive(Default)]
struct Fields {
    message: String,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let value = format!("{value:?}");
        for word in TEXT.split_whitespace() {
            assert!(
                !value.contains(word),
                "text leaked in field {}",
                field.name()
            );
        }
        if field.name() == "message" {
            self.message = value;
        }
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<(Level, String)>>>);

impl<S: Subscriber> Layer<S> for Trace {
    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
        attrs.record(&mut Fields::default());
    }

    fn on_record(&self, _: &Id, values: &Record<'_>, _: Context<'_, S>) {
        values.record(&mut Fields::default());
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let meta = event.metadata();
        if meta.target() == "yard_ui::text_input::editing" {
            self.0.lock().unwrap().push((*meta.level(), fields.message));
        }
    }
}

#[gpui::test]
fn word_drag_traces_only_start_and_extension_without_text(cx: &mut TestAppContext) {
    let mut f = text_area_support::Fixture::new(cx, 480., Some(3), false);
    f.cx.simulate_input(TEXT);
    f.draw();
    let start = f.bounds(2..3).center();
    let end = f.bounds(16..17).center();
    let trace = Trace::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        f.cx.simulate_event(MouseDownEvent {
            position: start,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        f.cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        f.cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    });
    assert_eq!(f.read(TextArea::selection), 0..TEXT.len());
    assert_eq!(
        *trace.0.lock().unwrap(),
        [
            (Level::TRACE, "starting pointer selection".to_owned()),
            (Level::TRACE, "extending pointer selection".to_owned()),
        ]
    );
}
