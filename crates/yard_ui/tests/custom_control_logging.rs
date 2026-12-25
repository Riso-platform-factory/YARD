//! YARD#165 item 7: logging test for `yard_ui::CustomControl`.
//!
//! Alone in this binary: captures tracing output with
//! `tracing::subscriber::with_default` and a shared mutex lock, matching
//! `button_logging.rs` and `toggle_button_group_logging.rs`. (`yard_ui` sits
//! below `yard_test` in the crate graph, so `yard_test::capture_trace` cannot
//! be used here.)
//!
//! Contract (`docs/src/development/keyboard-navigation.md`):
//! - A `CustomControl` click runs in a `custom-control-click` span at `DEBUG`
//!   with its `id`.
//! - A disabled control never runs `on_click` and opens no click span.

use gpui::{
    FocusHandle, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::{CustomControl, Label, v_flex};

gpui::actions!(custom_control_logging_test, [FocusNext]);

type Fields = BTreeMap<String, String>;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct Values(Fields);

impl Visit for Values {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Entry {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
    parents: Vec<u64>,
}

impl Entry {
    fn new(metadata: &Metadata<'static>, fields: Values, parents: Vec<u64>) -> Self {
        Self {
            name: metadata.name(),
            target: metadata.target(),
            level: *metadata.level(),
            fields: fields.0,
            parents,
        }
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(|value| value.trim_matches('"'))
    }
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, Entry>,
    entered: Vec<u64>,
    events: Vec<Entry>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut values = Values::default();
        attributes.record(&mut values);
        let mut data = self.0.lock().unwrap();
        let id = data.spans.len() as u64 + 1;
        let parents = data.entered.clone();
        data.spans
            .insert(id, Entry::new(attributes.metadata(), values, parents));
        span::Id::from_u64(id)
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        let mut fields = Values::default();
        values.record(&mut fields);
        if let Some(span) = self.0.lock().unwrap().spans.get_mut(&id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Values::default();
        event.record(&mut fields);
        let mut data = self.0.lock().unwrap();
        let parents = data.entered.clone();
        data.events
            .push(Entry::new(event.metadata(), fields, parents));
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &span::Id) {
        let mut data = self.0.lock().unwrap();
        if let Some(position) = data
            .entered
            .iter()
            .rposition(|entered| *entered == id.into_u64())
        {
            data.entered.remove(position);
        }
    }
}

const ENABLED_ID: &str = "pin-control";
const DISABLED_ID: &str = "disabled-pin";

struct Page {
    enabled_focus: FocusHandle,
    disabled_focus: FocusHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .id("host")
            .key_context("Host")
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .p_6()
            .gap_6()
            .items_start()
            .child(
                div().debug_selector(|| "ENABLED".into()).child(
                    CustomControl::new(ENABLED_ID, self.enabled_focus.clone(), "Pin")
                        .on_click(|_, _| {
                            tracing::debug!("handled pin");
                        })
                        .px_3()
                        .py_1()
                        .child(Label::new("Pin")),
                ),
            )
            .child(
                div().debug_selector(|| "DISABLED".into()).child(
                    CustomControl::new(DISABLED_ID, self.disabled_focus.clone(), "Disabled pin")
                        .disabled(true)
                        .on_click(|_, _| {
                            tracing::debug!("handled disabled pin");
                        })
                        .px_3()
                        .py_1()
                        .child(Label::new("Disabled pin")),
                ),
            )
    }
}

fn step_frames(visual: &mut VisualTestContext, frames: usize) {
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    step_frames(visual, 1);
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(center, None, modifiers);
    visual.simulate_mouse_down(center, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(center, MouseButton::Left, modifiers);
    step_frames(visual, 1);
}

#[gpui::test]
fn a_click_runs_in_a_custom_control_click_span(cx: &mut TestAppContext) {
    let _lock = lock();
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new("tab", FocusNext, Some("Host"))]);
    });
    let window = cx.open_window(size(px(400.), px(240.)), |_, cx| Page {
        enabled_focus: cx.focus_handle(),
        disabled_focus: cx.focus_handle(),
    });
    let (enabled_focus, disabled_focus) = window
        .read_with(cx, |page, _| {
            (page.enabled_focus.clone(), page.disabled_focus.clone())
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        // Enabled: mouse click, enter, space, and accessibility Click.
        click_selector(&mut visual, "ENABLED");
        visual.update(|window, cx| window.focus(&enabled_focus, cx));
        step_frames(&mut visual, 1);
        press_key(&mut visual, "enter");
        press_key(&mut visual, "space");
        let enabled_control = CustomControl::new(ENABLED_ID, enabled_focus.clone(), "Pin")
            .on_click(|_, _| {
                tracing::debug!("handled pin");
            });
        visual.update(|window, cx| enabled_control.a11y_click(window, cx));

        // Disabled: mouse click and accessibility Click produce no span or event.
        click_selector(&mut visual, "DISABLED");
        let disabled_control =
            CustomControl::new(DISABLED_ID, disabled_focus.clone(), "Disabled pin")
                .disabled(true)
                .on_click(|_, _| {
                    tracing::debug!("handled disabled pin");
                });
        visual.update(|window, cx| disabled_control.a11y_click(window, cx));
    });

    let captured = trace.0.lock().unwrap();
    let clicks: Vec<_> = captured
        .spans
        .iter()
        .filter(|(_, span)| span.name == "custom-control-click")
        .collect();
    assert_eq!(
        clicks.len(),
        4,
        "each enabled click path opens one custom-control-click span: {clicks:#?}"
    );
    for (span_id, span) in clicks {
        assert!(
            span.target.starts_with("yard_ui"),
            "span target must be in yard_ui: {span:?}"
        );
        assert_eq!(
            span.level,
            Level::DEBUG,
            "custom-control-click must log at debug: {span:?}"
        );
        assert_eq!(
            span.field("id"),
            Some(ENABLED_ID),
            "custom-control-click must carry the control's id: {span:?}"
        );
        let events_in_span: Vec<_> = captured
            .events
            .iter()
            .filter(|event| event.parents.contains(span_id))
            .collect();
        assert!(
            events_in_span
                .iter()
                .any(|event| event.level == Level::DEBUG
                    && event.field("message") == Some("handled pin")),
            "the owner's line must run inside the custom-control-click span: {events_in_span:#?}"
        );
        assert!(
            events_in_span
                .iter()
                .all(|event| event.level != Level::WARN && event.level != Level::ERROR),
            "an enabled click must not emit WARN or ERROR: {events_in_span:#?}"
        );
    }
    assert!(
        !captured
            .events
            .iter()
            .any(|event| event.field("message") == Some("handled disabled pin")),
        "a disabled control must never run on_click: {:?}",
        captured.events
    );
}
