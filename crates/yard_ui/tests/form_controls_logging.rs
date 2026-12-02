#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;

use form_text::Editor;
use gpui::{IntoElement, Keystroke, TestAppContext};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::Form;
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::{CheckState, Checkbox, RadioGroup, Switch, TextInput};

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
