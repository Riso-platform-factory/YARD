//! Trace logging contract test for `c4-text-caret`:
//! one `TRACE` event `caret blink` per tick with only the field `on`,
//! carrying no text and no id, in its own binary so `tracing` callsite
//! caching cannot race with other tests.

use gpui::{
    AppContext as _, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::{TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, v_flex};

const BLINK: Duration = Duration::from_millis(500);
const SECRET: &str = "sentinel-caret-secret-9f3c7e";

#[derive(Default)]
struct Values(BTreeMap<String, String>);

impl Visit for Values {
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct EventRecord {
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct Trace {
    events: Arc<Mutex<Vec<EventRecord>>>,
    spans: Arc<Mutex<Vec<String>>>,
}

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::TRACE
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut values = Values::default();
        attributes.record(&mut values);
        let mut spans = self.spans.lock().unwrap_or_else(|e| e.into_inner());
        let id = spans.len() as u64 + 1;
        spans.push(format!("{} {:?}", attributes.metadata().name(), values.0));
        span::Id::from_u64(id)
    }

    fn record(&self, _: &span::Id, values: &span::Record<'_>) {
        let mut recorded = Values::default();
        values.record(&mut recorded);
        self.spans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("{:?}", recorded.0));
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut values = Values::default();
        event.record(&mut values);
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(EventRecord {
                level: *event.metadata().level(),
                fields: values.0,
            });
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

#[derive(Clone, Copy, Debug)]
enum FieldKind {
    Input,
    Area,
}

enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
        }
    }

    fn set_text(&self, text: &str, cx: &mut gpui::App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }
}

struct Host {
    other: FocusHandle,
    field: FieldEntity,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let element = match &self.field {
            FieldEntity::Input(e) => e.clone().into_any_element(),
            FieldEntity::Area(e) => e.clone().into_any_element(),
        };
        v_flex()
            .size_full()
            .p(px(16.))
            .child(div().id("other").track_focus(&self.other).h(px(20.)))
            .child(div().w(px(320.)).child(element))
    }
}

fn check_kind(cx: &mut TestAppContext, kind: FieldKind) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        cx.set_reduce_motion(false);
    });
    let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
        let other = cx.focus_handle().tab_stop(true);
        let field = match kind {
            FieldKind::Input => FieldEntity::Input(cx.new(|cx| TextInput::new(window, cx))),
            FieldKind::Area => FieldEntity::Area(cx.new(|cx| TextArea::new(window, cx).rows(4))),
        };
        Host { other, field }
    });
    let (other, focus) = window
        .read_with(cx, |host, cx| {
            (host.other.clone(), host.field.focus_handle(cx))
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        other.focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    window
        .update(cx, |host, _, cx| host.field.set_text(SECRET, cx))
        .unwrap();
    visual.run_until_parked();

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        visual.update(|window, cx| {
            focus.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
    });

    let events = trace.events.lock().unwrap_or_else(|e| e.into_inner());
    let blinks: Vec<&EventRecord> = events
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some("caret blink"))
        .collect();
    assert_eq!(
        blinks.len(),
        3,
        "{kind:?}: expected one `caret blink` trace event per tick, got {events:?}"
    );
    let expected_on = ["false", "true", "false"];
    for (event, expected) in blinks.iter().zip(expected_on) {
        assert_eq!(event.level, Level::TRACE, "{kind:?}: {event:?}");
        assert_eq!(
            event.fields.len(),
            2,
            "{kind:?}: `caret blink` must carry only message and `on`, got {event:?}"
        );
        assert_eq!(
            event.fields.get("on").map(String::as_str),
            Some(expected),
            "{kind:?}: unexpected `on` value in {event:?}"
        );
    }
    for event in events.iter() {
        for (k, v) in &event.fields {
            assert!(
                !k.contains(SECRET) && !v.contains(SECRET),
                "{kind:?}: trace event must not contain field text: {event:?}"
            );
        }
    }
    let spans = trace.spans.lock().unwrap_or_else(|e| e.into_inner());
    for span in spans.iter() {
        assert!(
            !span.contains(SECRET),
            "{kind:?}: trace span must not contain field text: {span:?}"
        );
    }
    drop(spans);
    drop(events);

    // No `caret blink` line while the window is inactive.
    let inactive_trace = Trace::default();
    tracing::subscriber::with_default(inactive_trace.clone(), || {
        visual.deactivate_window();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
    });
    let while_inactive = inactive_trace
        .events
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let inactive_blinks: Vec<&EventRecord> = while_inactive
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some("caret blink"))
        .collect();
    assert!(
        inactive_blinks.is_empty(),
        "{kind:?}: expected no `caret blink` event while window is inactive, got {inactive_blinks:?}"
    );
    drop(while_inactive);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();

    // No `caret blink` line after blur.
    let quiet_trace = Trace::default();
    tracing::subscriber::with_default(quiet_trace.clone(), || {
        visual.update(|window, cx| {
            other.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
    });
    let after_blur = quiet_trace.events.lock().unwrap_or_else(|e| e.into_inner());
    let blur_blinks: Vec<&EventRecord> = after_blur
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some("caret blink"))
        .collect();
    assert!(
        blur_blinks.is_empty(),
        "{kind:?}: expected no `caret blink` event after blur, got {blur_blinks:?}"
    );
    drop(after_blur);

    // No `caret blink` line with reduced motion on.
    let rm_trace = Trace::default();
    tracing::subscriber::with_default(rm_trace.clone(), || {
        visual.update(|window, cx| {
            cx.set_reduce_motion(true);
            focus.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
    });
    let under_rm = rm_trace.events.lock().unwrap_or_else(|e| e.into_inner());
    let rm_blinks: Vec<&EventRecord> = under_rm
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some("caret blink"))
        .collect();
    assert!(
        rm_blinks.is_empty(),
        "{kind:?}: expected no `caret blink` event with reduced motion, got {rm_blinks:?}"
    );
}

#[gpui::test]
fn caret_blink_logs_only_on_flag_per_tick(cx: &mut TestAppContext) {
    check_kind(cx, FieldKind::Input);
    check_kind(cx, FieldKind::Area);
}
