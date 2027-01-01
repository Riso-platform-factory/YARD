//! Current tracing promises for the six core interactive controls of `yard_ui`
//! that are not already covered by existing logging tests.
//!
//! Alone in this binary: captures tracing output with
//! `tracing::subscriber::with_default` and a shared mutex lock.

#[allow(dead_code)]
#[path = "support/control_promises.rs"]
mod control_support;
#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform;

use control_support::{BuildOptions, ControlKind, build_control, run_a11y_action};
use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::Action as A11yAction, div, px, size,
};
use std::{
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::v_flex;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

type Fields = BTreeMap<String, String>;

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

#[derive(Clone, Debug)]
struct Entry {
    name: &'static str,
    level: Level,
    fields: Fields,
    parents: Vec<u64>,
}

impl Entry {
    fn new(metadata: &Metadata<'static>, fields: Values, parents: Vec<u64>) -> Self {
        Self {
            name: metadata.name(),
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

impl Trace {
    fn snapshot(&self) -> CapturedSnapshot {
        let data = self.0.lock().unwrap();
        CapturedSnapshot {
            spans: data.spans.clone(),
            events: data.events.clone(),
        }
    }
}

struct CapturedSnapshot {
    spans: BTreeMap<u64, Entry>,
    events: Vec<Entry>,
}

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
        if let Some(pos) = data
            .entered
            .iter()
            .rposition(|entered| *entered == id.into_u64())
        {
            data.entered.remove(pos);
        }
    }
}

fn capture_a11y_action(kind: ControlKind, disabled: bool, action: A11yAction) -> CapturedSnapshot {
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let _ = run_a11y_action(kind, disabled, true, false, Some(action));
    });
    trace.snapshot()
}

struct Host {
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_4().child(build_control(
            self.kind,
            BuildOptions {
                disabled: self.disabled,
                with_handler: self.with_handler,
                focus: Some(self.focus.clone()),
                on_activate: Rc::new(|| {}),
            },
        ))
    }
}

fn open_visual(
    cx: &mut TestAppContext,
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
) -> (VisualTestContext, FocusHandle) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(360.), px(240.)), move |_, cx| Host {
        kind,
        disabled,
        with_handler,
        focus: cx.focus_handle(),
    });
    let focus = window.read_with(cx, |host, _| host.focus.clone()).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    (visual, focus)
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn click_control(visual: &mut VisualTestContext, kind: ControlKind) {
    let center = visual
        .debug_bounds(kind.selector())
        .unwrap_or_else(|| panic!("missing bounds for {}", kind.selector()))
        .center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(center, None, modifiers);
    visual.simulate_mouse_down(center, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(center, MouseButton::Left, modifiers);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn assert_refusal(
    snapshot: &CapturedSnapshot,
    kind: ControlKind,
    via: &str,
    expected: Option<(&str, &[(&str, &str)])>,
) {
    let refusals: Vec<_> = snapshot
        .events
        .iter()
        .filter(|event| {
            event
                .field("message")
                .is_some_and(|message| message.contains("refused"))
        })
        .collect();
    match expected {
        None => assert!(
            refusals.is_empty(),
            "disabled {} via {via} emitted unexpected refusal: {refusals:#?}",
            kind.name()
        ),
        Some((message, fields)) => {
            assert_eq!(
                refusals.len(),
                1,
                "disabled {} via {via} must emit one refusal, got {refusals:#?}",
                kind.name()
            );
            let event = refusals[0];
            assert_eq!(event.level, Level::TRACE, "{} via {via}", kind.name());
            assert_eq!(
                event.field("message"),
                Some(message),
                "{} via {via}",
                kind.name()
            );
            for &(key, value) in fields {
                assert_eq!(
                    event.field(key),
                    Some(value),
                    "{} via {via} field {key}",
                    kind.name()
                );
            }
            assert_eq!(
                event.fields.len(),
                fields.len() + 1,
                "{} via {via} unexpected extra fields: {:?}",
                kind.name(),
                event.fields
            );
        }
    }
}

#[gpui::test]
fn disabled_refusal_logs(cx: &mut TestAppContext) {
    let _lock = lock();
    struct Spec {
        kind: ControlKind,
        pointer: Option<(&'static str, &'static [(&'static str, &'static str)])>,
        focus: Option<(&'static str, &'static [(&'static str, &'static str)])>,
        click: Option<(&'static str, &'static [(&'static str, &'static str)])>,
    }
    let table = [
        Spec {
            kind: ControlKind::Checkbox,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::Switch,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::RadioOption,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::Button,
            pointer: Some(("button pointer refused", &[("reason", "disabled")])),
            focus: None,
            click: Some(("button action refused", &[("reason", "disabled")])),
        },
        Spec {
            kind: ControlKind::IconButton,
            pointer: Some(("button pointer refused", &[("reason", "disabled")])),
            focus: None,
            click: Some(("button action refused", &[("reason", "disabled")])),
        },
        Spec {
            kind: ControlKind::CustomControl,
            pointer: Some(("custom control pointer refused", &[("reason", "disabled")])),
            focus: Some(("custom control focus refused", &[("reason", "disabled")])),
            click: Some((
                "custom control click refused",
                &[("id", "cp-custom-control"), ("reason", "disabled")],
            )),
        },
    ];

    assert_eq!(table.len(), ControlKind::ALL.len());
    for spec in table {
        let (mut visual, _focus) = open_visual(cx, spec.kind, true, true);
        let pointer_trace = Trace::default();
        tracing::subscriber::with_default(pointer_trace.clone(), || {
            click_control(&mut visual, spec.kind);
        });
        assert_refusal(
            &pointer_trace.snapshot(),
            spec.kind,
            "pointer",
            spec.pointer,
        );

        let focus_snap = capture_a11y_action(spec.kind, true, A11yAction::Focus);
        assert_refusal(&focus_snap, spec.kind, "a11y focus", spec.focus);

        let click_snap = capture_a11y_action(spec.kind, true, A11yAction::Click);
        assert_refusal(&click_snap, spec.kind, "a11y click", spec.click);
    }
}

#[gpui::test]
fn disabled_button_without_handler_pointer_refusal_logs(cx: &mut TestAppContext) {
    let _lock = lock();
    for kind in [ControlKind::Button, ControlKind::IconButton] {
        let (mut visual, _focus) = open_visual(cx, kind, true, false);
        let pointer_trace = Trace::default();
        tracing::subscriber::with_default(pointer_trace.clone(), || {
            click_control(&mut visual, kind);
        });
        assert_refusal(
            &pointer_trace.snapshot(),
            kind,
            "pointer without handler",
            Some(("button pointer refused", &[("reason", "disabled")])),
        );
    }
}

struct LoadingButtonHost;

impl Render for LoadingButtonHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_4().child(
            div()
                .debug_selector(|| ControlKind::Button.selector().into())
                .child(
                    yard_ui::Button::new(ControlKind::Button.id(), ControlKind::Button.label())
                        .loading(true)
                        .on_click(|_, _| {}),
                ),
        )
    }
}

#[gpui::test]
fn loading_button_pointer_refusal_logs(cx: &mut TestAppContext) {
    let _lock = lock();
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(360.), px(240.)), |_, _| LoadingButtonHost);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let pointer_trace = Trace::default();
    tracing::subscriber::with_default(pointer_trace.clone(), || {
        click_control(&mut visual, ControlKind::Button);
    });
    let snap = pointer_trace.snapshot();
    assert_refusal(
        &snap,
        ControlKind::Button,
        "loading pointer",
        Some(("button action refused", &[("reason", "loading")])),
    );
    assert!(
        snap.spans.values().all(|span| span.name != "button-click"),
        "loading button must not open button-click span"
    );
}

#[gpui::test]
fn activation_groups_and_fields_match_current_behavior(cx: &mut TestAppContext) {
    let _lock = lock();
    struct Spec {
        kind: ControlKind,
        group: &'static str,
        control_field: Option<&'static str>,
        a11y_wrapper: Option<&'static str>,
    }
    let table = [
        Spec {
            kind: ControlKind::Checkbox,
            group: "form-control-change",
            control_field: Some("checkbox"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::Switch,
            group: "form-control-change",
            control_field: Some("switch"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::RadioOption,
            group: "form-control-change",
            control_field: Some("radio_group"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::Button,
            group: "button-click",
            control_field: None,
            a11y_wrapper: None,
        },
        Spec {
            kind: ControlKind::IconButton,
            group: "button-click",
            control_field: None,
            a11y_wrapper: None,
        },
    ];

    for spec in table {
        let check = |snap: &CapturedSnapshot, via: &str, expect_a11y: bool| {
            let groups: Vec<_> = snap
                .spans
                .iter()
                .filter(|(_, span)| span.name == spec.group)
                .collect();
            assert_eq!(
                groups.len(),
                1,
                "{} via {via} must open one {} span, got {groups:#?}",
                spec.kind.name(),
                spec.group
            );
            let (span_id, span) = groups[0];
            assert_eq!(span.level, Level::DEBUG, "{} via {via}", spec.kind.name());
            assert_eq!(
                span.field("id"),
                Some(spec.kind.span_id()),
                "{} via {via} id field",
                spec.kind.name()
            );
            if let Some(control) = spec.control_field {
                assert_eq!(
                    span.field("control"),
                    Some(control),
                    "{} via {via} control field",
                    spec.kind.name()
                );
            }

            let wrappers: Vec<_> = snap
                .spans
                .iter()
                .filter(|(_, s)| s.name == "form-control-a11y")
                .collect();
            if expect_a11y && let Some(wrapper_name) = spec.a11y_wrapper {
                assert_eq!(
                    wrappers.len(),
                    1,
                    "{} via {via} must open one {wrapper_name} span",
                    spec.kind.name()
                );
                let (wrapper_id, wrapper) = wrappers[0];
                assert_eq!(wrapper.level, Level::INFO);
                assert_eq!(wrapper.field("control"), spec.control_field);
                assert_eq!(wrapper.field("action"), Some("click"));
                assert!(
                    span.parents.contains(wrapper_id),
                    "{} via {via}: {} must run inside {wrapper_name}",
                    spec.kind.name(),
                    spec.group
                );
            } else {
                assert!(
                    wrappers.is_empty(),
                    "{} via {via} must not open form-control-a11y: {wrappers:#?}",
                    spec.kind.name()
                );
            }
            let _ = span_id;
        };

        // Pointer click (checks exact count == 1 for form controls; Button/IconButton checked for parity).
        let (mut visual, focus) = open_visual(cx, spec.kind, false, true);
        let pointer_trace = Trace::default();
        tracing::subscriber::with_default(pointer_trace.clone(), || {
            click_control(&mut visual, spec.kind);
        });
        check(&pointer_trace.snapshot(), "pointer", false);

        // Enter & Space.
        visual.update(|window, cx| window.focus(&focus, cx));
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for key in ["enter", "space"] {
            let key_trace = Trace::default();
            tracing::subscriber::with_default(key_trace.clone(), || {
                press_key(&mut visual, key);
            });
            check(&key_trace.snapshot(), key, false);
        }

        // Real AccessKit Action::Click.
        let a11y_snap = capture_a11y_action(spec.kind, false, A11yAction::Click);
        check(&a11y_snap, "a11y click", true);
    }
}
