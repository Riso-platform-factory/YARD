#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;

#[allow(dead_code)]
#[path = "support/number_field.rs"]
mod number_fixture;

use form_text::Editor;
use gpui::{
    IntoElement, Keystroke, Modifiers, MouseButton, ParentElement, Styled, TestAppContext,
    accesskit::Action, div, point, px,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::Form;
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::{CheckState, Checkbox, NumberField, RadioGroup, Slider, Switch, TextInput, v_flex};

type Fields = BTreeMap<String, String>;

/// The `valid` and `clamped` fields of one `number-field-commit` group.
type Commit = (String, String);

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
        self.0
            .lock()
            .unwrap()
            .spans
            .get_mut(&id.into_u64())
            .unwrap()
            .fields
            .extend(fields.0);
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
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

#[gpui::test]
fn form_changes_and_a11y_actions_are_grouped_and_disabled_actions_only_trace(
    cx: &mut TestAppContext,
) {
    let checkbox = || {
        Checkbox::new("logging-checkbox", "Checkbox", CheckState::Unchecked).on_change(|_, _, _| {})
    };
    let mut check = Form::open(cx, move || checkbox().into_any_element());
    let mut switch = Form::open(cx, || {
        Switch::new("logging-switch", "Switch", false)
            .on_toggle(|_, _, _| {})
            .into_any_element()
    });
    let mut radio = Form::open(cx, || {
        RadioGroup::new("logging-radio", "Radio group")
            .option("logging-radio-option", "Option")
            .on_change(|_, _, _| {})
            .into_any_element()
    });
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        check.click("checkbox-indicator");
        switch.click("logging-switch");
        radio.click("logging-radio-option");
        check
            .visual
            .update(|window, cx| checkbox().a11y_click(window, cx));
    });
    {
        let captured = trace.0.lock().unwrap();
        for (controls, id) in [
            (&["checkbox"][..], "logging-checkbox"),
            (&["switch"][..], "logging-switch"),
            (
                &["radio", "radio-group", "radio_group"][..],
                "logging-radio",
            ),
        ] {
            assert!(
                captured.spans.iter().any(|(span_id, span)| {
                    span.name == "form-control-change"
                        && span
                            .fields
                            .get("control")
                            .is_some_and(|value| controls.contains(&value.trim_matches('"')))
                        && span
                            .fields
                            .get("id")
                            .is_some_and(|value| value.trim_matches('"') == id)
                        && captured.events.iter().any(|event| {
                            event.parents.contains(span_id) && event.level == Level::DEBUG
                        })
                }),
                "expected form-control-change and a DEBUG event for {id}"
            );
        }
        assert!(
            captured.spans.values().any(|span| {
                span.name == "form-control-a11y"
                    && span
                        .fields
                        .get("control")
                        .is_some_and(|value| value.trim_matches('"') == "checkbox")
                    && span
                        .fields
                        .get("action")
                        .is_some_and(|value| value.trim_matches('"').eq_ignore_ascii_case("click"))
            }),
            "the checkbox accessibility click opens its own group"
        );
    }

    let refused = Trace::default();
    tracing::subscriber::with_default(refused.clone(), || {
        check
            .visual
            .update(|window, cx| checkbox().disabled(true).a11y_click(window, cx));
    });
    let captured = refused.0.lock().unwrap();
    let entries: Vec<_> = captured
        .spans
        .values()
        .chain(&captured.events)
        .filter(|entry| entry.target.starts_with("yard_ui"))
        .collect();
    assert!(
        entries.iter().any(|entry| {
            entry
                .fields
                .get("message")
                .is_some_and(|message| message.contains("disabled"))
                || entry
                    .fields
                    .values()
                    .any(|value| value.trim_matches('"') == "disabled")
        }),
        "a disabled attempt is traced"
    );
    assert!(
        entries.iter().all(|entry| entry.level == Level::TRACE),
        "{entries:?}"
    );
    drop(captured);
    assert_text_field_limit_logging(cx);
    assert_number_and_slider_logging(cx);
    assert_number_step_and_commit_logging(cx);
    assert_lost_slider_drag_logging(cx);
}

fn assert_text_field_limit_logging(cx: &mut TestAppContext) {
    const TYPED: &str = "form-typed-secret";
    const PASSWORD: &str = "form-password-secret";
    const CLIPPED: &str = "👩🏽‍💻e\u{301}";
    const DISCARDED: &str = "form-discarded-secret";
    let pasted = format!("{CLIPPED}{DISCARDED}");
    let mut editor = Editor::open(cx, TextInput::new);
    editor.focus();
    let logs = Trace::default();
    tracing::subscriber::with_default(logs.clone(), || {
        for (masked, value) in [(false, TYPED), (true, PASSWORD)] {
            editor.update(|input, _, cx| input.set_masked(masked, cx));
            editor.set_text("");
            editor.view.update(|window, cx| {
                window.dispatch_keystroke(
                    Keystroke {
                        key: "a".into(),
                        key_char: Some(value.into()),
                        ..Default::default()
                    },
                    cx,
                );
            });
            assert_eq!(editor.text(), value);
        }
        editor.set_text("");
        editor.update(|input, _, cx| input.set_max_length(Some(2), cx));
        editor.draw();
        editor.paste(&pasted);
        assert_eq!(editor.text(), CLIPPED);
    });

    let logs = logs.0.lock().unwrap();
    let before = pasted.len().to_string();
    let after = CLIPPED.len().to_string();
    assert!(
        logs.spans.iter().any(|(span_id, span)| {
            span.name == "text-field-limit"
                && span
                    .fields
                    .get("id")
                    .is_some_and(|id| !id.trim_matches('"').is_empty())
                && logs.events.iter().any(|event| {
                    event.parents.contains(span_id)
                        && event.level == Level::DEBUG
                        && event.fields.values().any(|field| field == &before)
                        && event.fields.values().any(|field| field == &after)
                })
        }),
        "expected a text-field-limit span with a DEBUG event carrying both byte lengths"
    );
    for entry in logs.spans.values().chain(&logs.events) {
        for (key, value) in &entry.fields {
            for secret in [TYPED, PASSWORD, CLIPPED, DISCARDED, &pasted] {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "leak in field {key}"
                );
            }
        }
    }
}

fn assert_number_and_slider_logging(cx: &mut TestAppContext) {
    const ACCEPTED: &str = "617.4291";
    const CLAMPED: &str = "98672.5413";
    const INVALID: &str = "private-invalid-number";
    let mut editor = number_fixture::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 999.)
            .precision(4)
            .value(2.)
    });
    let slider = || Slider::new("logging-slider", "Volume", 25.).on_change(|_, _, _| {});
    let mut form = Form::open(cx, move || {
        div().w(px(300.)).child(slider()).into_any_element()
    });
    form.key("tab");

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        number_fixture::focus(&mut editor);
        for input in [ACCEPTED, CLAMPED, INVALID] {
            number_fixture::type_text(&mut editor, input);
            editor.keys("enter");
        }
        editor.update(|field, window, cx| field.a11y_action(Action::Decrement, None, window, cx));
        form.key("right");
        form.visual
            .update(|window, cx| slider().a11y_action(Action::Increment, None, window, cx));
    });
    {
        let captured = trace.0.lock().unwrap();
        let commit = |valid: &str, clamped: &str| {
            captured.spans.iter().any(|(span_id, span)| {
                span.name == "number-field-commit"
                    && span
                        .fields
                        .get("id")
                        .is_some_and(|id| !id.trim_matches('"').is_empty())
                    && captured.events.iter().any(|event| {
                        event.parents.contains(span_id)
                            && event.level == Level::DEBUG
                            && event
                                .fields
                                .get("valid")
                                .is_some_and(|value| value == valid)
                            && event
                                .fields
                                .get("clamped")
                                .is_some_and(|value| value == clamped)
                    })
            })
        };
        assert!(commit("true", "false"), "ordinary valid commit");
        assert!(commit("true", "true"), "clamped commit");
        assert!(commit("false", "false"), "invalid commit");

        for (names, action) in [
            (&["number-field", "number_field", "number"][..], "decrement"),
            (&["slider"][..], "increment"),
        ] {
            assert!(
                captured.spans.iter().any(|(span_id, span)| {
                    span.name == "form-control-change"
                        && span
                            .fields
                            .get("control")
                            .is_some_and(|control| names.contains(&control.trim_matches('"')))
                        && span
                            .fields
                            .get("id")
                            .is_some_and(|id| !id.trim_matches('"').is_empty())
                        && captured.events.iter().any(|event| {
                            event.parents.contains(span_id) && event.level == Level::DEBUG
                        })
                }),
                "missing change group for {names:?}"
            );
            assert!(
                captured.spans.values().any(|span| {
                    span.name == "form-control-a11y"
                        && span
                            .fields
                            .get("control")
                            .is_some_and(|control| names.contains(&control.trim_matches('"')))
                        && span.fields.get("action").is_some_and(|value| {
                            value.trim_matches('"').eq_ignore_ascii_case(action)
                        })
                }),
                "missing accessibility group for {names:?}"
            );
        }
        for entry in captured.spans.values().chain(&captured.events) {
            for (key, value) in &entry.fields {
                for secret in [ACCEPTED, CLAMPED, INVALID] {
                    assert!(
                        !key.contains(secret) && !value.contains(secret),
                        "leak in field {key}"
                    );
                }
            }
        }
    }

    let track = form.bounds("slider-track");
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    let drag = Trace::default();
    tracing::subscriber::with_default(drag.clone(), || {
        for x in [
            track.left() + track.size.width / 4.,
            track.right() + px(10.),
        ] {
            form.visual.simulate_mouse_move(
                point(x, track.center().y),
                MouseButton::Left,
                Modifiers::default(),
            );
        }
    });
    form.visual
        .simulate_mouse_up(track.center(), MouseButton::Left, Modifiers::default());
    let drag = drag.0.lock().unwrap();
    let entries: Vec<_> = drag
        .spans
        .values()
        .chain(&drag.events)
        .filter(|entry| entry.target.starts_with("yard_ui"))
        .collect();
    assert!(
        entries.iter().all(|entry| entry.level == Level::TRACE),
        "{entries:?}"
    );

    let warning = Trace::default();
    tracing::subscriber::with_default(warning.clone(), || {
        let mut bad = Form::open(cx, || {
            v_flex()
                .w(px(300.))
                .child(Slider::new("bad-range-one", "Equal", 4.).range(4., 4.))
                .child(Slider::new("bad-range-two", "Reversed", 4.).range(5., 1.))
                .child(Slider::new("nonfinite-slider", "Non-finite", f64::NAN))
                .into_any_element()
        });
        for _ in 0..4 {
            bad.draw();
        }
    });
    let warning = warning.0.lock().unwrap();
    for id in ["bad-range-one", "bad-range-two", "nonfinite-slider"] {
        let count = warning
            .events
            .iter()
            .filter(|event| {
                let has_id = |entry: &Entry| {
                    entry
                        .fields
                        .get("id")
                        .is_some_and(|value| value.trim_matches('"') == id)
                };
                event.level == Level::WARN
                    && (has_id(event)
                        || event
                            .parents
                            .iter()
                            .any(|parent| has_id(&warning.spans[parent])))
            })
            .count();
        assert_eq!(count, 1, "{id} should warn exactly once across redraws");
    }
}

const NUMBER_FIELD_NAMES: [&str; 3] = ["number-field", "number_field", "number"];

/// The `form-control-change` groups of a number field, each with a `DEBUG` line.
fn number_changes(captured: &Captured) -> usize {
    captured
        .spans
        .iter()
        .filter(|(span_id, span)| {
            span.name == "form-control-change"
                && span
                    .fields
                    .get("control")
                    .is_some_and(|control| NUMBER_FIELD_NAMES.contains(&control.trim_matches('"')))
                && span
                    .fields
                    .get("id")
                    .is_some_and(|id| !id.trim_matches('"').is_empty())
                && captured
                    .events
                    .iter()
                    .any(|event| event.parents.contains(span_id) && event.level == Level::DEBUG)
        })
        .count()
}

/// One entry per `number-field-commit` group: what its `DEBUG` line says, or
/// two empty strings when the group has no id or no such line.
fn number_commits(captured: &Captured) -> Vec<Commit> {
    captured
        .spans
        .iter()
        .filter(|(_, span)| span.name == "number-field-commit")
        .map(|(span_id, span)| {
            let named = span
                .fields
                .get("id")
                .is_some_and(|id| !id.trim_matches('"').is_empty());
            captured
                .events
                .iter()
                .filter(|event| {
                    named && event.parents.contains(span_id) && event.level == Level::DEBUG
                })
                .find_map(|event| {
                    Some((
                        event.fields.get("valid")?.clone(),
                        event.fields.get("clamped")?.clone(),
                    ))
                })
                .unwrap_or_default()
        })
        .collect()
}

fn assert_no_entered_number(captured: &Captured, secrets: &[&str], during: &str) {
    for entry in captured.spans.values().chain(&captured.events) {
        for (key, value) in &entry.fields {
            for secret in secrets {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "{during}: leak in field {key} of {}",
                    entry.name
                );
            }
        }
    }
}

/// A step that starts from the text being typed, and `commit(cx)` called by a
/// form: both are a user change (`form-control-change`), only `commit(cx)` is
/// a commit (`number-field-commit` with `valid` and `clamped`), and neither
/// logs the text or a number that comes from it.
fn assert_number_step_and_commit_logging(cx: &mut TestAppContext) {
    const TYPED: &str = "617.4291";
    const STEPPED: &str = "618.4291";
    const CLAMPED: &str = "98672.5413";
    const INVALID: &str = "private-invalid-number";
    const SECRETS: [&str; 4] = [TYPED, STEPPED, CLAMPED, INVALID];
    let commit = |valid: &str, clamped: &str| -> Commit { (valid.to_owned(), clamped.to_owned()) };

    // The field is at its maximum: only the typed number lets `up` change it.
    let mut editor = number_fixture::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 999.)
            .precision(4)
            .value(999.)
    });
    number_fixture::focus(&mut editor);

    let step = Trace::default();
    tracing::subscriber::with_default(step.clone(), || {
        number_fixture::type_text(&mut editor, TYPED);
        editor.keys("up");
    });
    {
        let captured = step.0.lock().unwrap();
        assert_eq!(
            number_changes(&captured),
            1,
            "a step from typed text is one user change, in one form-control-change group"
        );
        // A step is a change, not a commit, also when it starts from typed text.
        assert_eq!(
            number_commits(&captured),
            Vec::<Commit>::new(),
            "a step from typed text opens no number-field-commit group"
        );
        assert_no_entered_number(&captured, &SECRETS, "a step from typed text");
    }
    assert_eq!(editor.read(NumberField::value), 618.4291);

    for (typed, returned, group, changes) in [
        (TYPED, Some(617.4291), commit("true", "false"), 1),
        (CLAMPED, Some(999.), commit("true", "true"), 1),
        (INVALID, None, commit("false", "false"), 0),
    ] {
        let trace = Trace::default();
        let got: Option<f64> = tracing::subscriber::with_default(trace.clone(), || {
            number_fixture::type_text(&mut editor, typed);
            editor.update(|field, _, cx| field.commit(cx))
        });
        assert_eq!(got, returned, "commit(cx) of a typed text");
        let captured = trace.0.lock().unwrap();
        assert_eq!(
            number_commits(&captured),
            [group],
            "commit(cx) opens one number-field-commit group with valid and clamped \
             (returned {returned:?})"
        );
        assert_eq!(
            number_changes(&captured),
            changes,
            "commit(cx) logs a form-control-change only when the value changes \
             (returned {returned:?})"
        );
        assert_no_entered_number(&captured, &SECRETS, "commit(cx)");
    }
}

fn assert_lost_slider_drag_logging(cx: &mut TestAppContext) {
    let mut form = Form::open(cx, || {
        div()
            .w(px(300.))
            .child(
                Slider::new("lost-drag-logging", "Volume", 25.)
                    .on_change(|_, _, _| {})
                    .on_change_end(|_, _, _| {}),
            )
            .into_any_element()
    });
    let track = form.bounds("slider-track");
    let target = point(track.left() + track.size.width * 0.7, track.center().y);
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
    form.draw();

    let lost = Trace::default();
    tracing::subscriber::with_default(lost.clone(), || {
        form.visual
            .simulate_mouse_move(track.center(), None, Modifiers::default());
        form.visual.simulate_mouse_move(
            point(track.left(), track.center().y),
            None,
            Modifiers::default(),
        );
        form.visual
            .simulate_mouse_up(track.center(), MouseButton::Left, Modifiers::default());
    });
    let captured = lost.0.lock().unwrap();
    let ended: Vec<_> = captured
        .events
        .iter()
        .filter(|event| {
            event.target.starts_with("yard_ui")
                && event.level == Level::DEBUG
                && event
                    .fields
                    .get("message")
                    .is_some_and(|message| message.contains("slider drag ended without a release"))
        })
        .collect();
    assert_eq!(
        ended.len(),
        1,
        "expected one DEBUG 'slider drag ended without a release' event, got {:?}",
        captured.events
    );
    let warnings: Vec<_> = captured
        .events
        .iter()
        .filter(|event| event.target.starts_with("yard_ui") && event.level <= Level::WARN)
        .collect();
    assert!(
        warnings.is_empty(),
        "expected no WARN or ERROR events when a slider drag ends without a release, got {warnings:?}"
    );
}
